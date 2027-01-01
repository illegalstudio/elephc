//! Purpose:
//! Owns the PHP parameter-binding rules that let a declared parameter accept an argument
//! of a different type: coercive scalar binding (`string $s` accepting `42`), callable-name
//! strings (`callable $f` accepting `"strtoupper"`), and the `declare(strict_types=1)` mode
//! that switches every one of those conversions off.
//!
//! Called from:
//! - `crate::types::checker::functions::resolution` (acceptance + diagnostics)
//! - `crate::ir_lower::expr` (the matching argument rewrite)
//!
//! Key details:
//! - `strict_types` is decided by the file the *call site* is written in, not the file the
//!   callee is declared in, so the rejection below is driven by the checker's current statement
//!   (`crate::parser::ast::Stmt::strict_types`) and never by the callee's signature.
//! - Under `strict_types=1` the checker rejects the call outright, so EIR lowering never reaches
//!   the matching rewrite for a strict-mode violation. The rewrites stay coercive-only.
//! - The checker and EIR lowering MUST agree: every binding the checker accepts here is
//!   rewritten by lowering through `rewrite_param_bound_arg`, and nothing else is. A binding
//!   accepted without a matching rewrite would pass raw storage into a differently typed
//!   parameter slot.
//! - Coercion is expressed as the equivalent explicit PHP cast (`(string)`, `(bool)`) or as a
//!   replacement literal, so the runtime result is whatever elephc already produces for that
//!   cast — no separate conversion semantics to keep in sync.
//! - For runtime values, the generic classifier below permits only total coercions (every
//!   source value converts without a diagnostic). Partial coercions (`int $i` from a float or string) are limited to
//!   compile-time constants, because PHP signals their failure modes with a runtime
//!   `Deprecated:` notice or a `TypeError` and elephc has neither channel at a call boundary.
//! - Selected enum unpacks add runtime guards and precision diagnostics through EIR, then use the sibling scalar plan
//!   before parameter storage erases the declared member types.

use crate::parser::ast::{CallableTarget, CastType, Expr, ExprKind, StaticReceiver};
use crate::names::Name;
use crate::numeric_string::{scan_numeric_prefix, NumericScan};
use crate::types::PhpType;

mod union;
mod native_selections;
pub(crate) use native_selections::{
    native_selection_reference_receiver, native_selection_reference_receiver_type,
};
pub(crate) use union::{
    runtime_int_binding_needs_diagnostics, runtime_reference_param_acceptance,
    runtime_scalar_param_binding, runtime_strict_param_acceptance, runtime_weak_int_param_acceptance,
};

/// How a declared parameter binds an argument whose type does not already match.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParamBinding {
    /// PHP binds the argument unchanged; nothing to do.
    Identity,
    /// PHP coerces the argument exactly, with no notice and no failure mode. The argument is
    /// replaced by the equivalent explicit cast.
    Cast(CastType),
    /// PHP coerces a compile-time constant exactly. The argument is replaced by this literal.
    Const(ExprKind),
    /// The argument is a compile-time callable-name string bound to a `callable` parameter.
    /// Lowering materializes an invocation descriptor without creating a PHP Closure object.
    Callable(CallableTarget),
    /// PHP binds the argument but emits a runtime `Deprecated:` notice first. elephc has no
    /// runtime deprecation channel, so this is reported at compile time instead.
    Deprecated(String),
    /// PHP throws a `TypeError` when the call runs.
    TypeError(String),
    /// PHP would coerce, but only a runtime check can tell whether the conversion succeeds,
    /// and elephc cannot raise PHP's runtime notice/`TypeError` at a parameter boundary.
    NeedsRuntimeCheck(String),
    /// PHP binds the value unchanged and throws `TypeError` when it is not an instance of the
    /// declared class, or not an array for a declaration that names `array`. EIR lowering
    /// inserts the runtime guard.
    ObjectGuard,
    /// No PHP parameter-binding rule applies; the caller keeps its existing diagnostic.
    Rejected,
}

/// Runtime acceptance classes carried by managed typed-property reference cells.
///
/// The codes are shared by EIR lowering, which selects one from the property's declared type,
/// and the runtime guard, which enforces it before a callee write is coerced into the cell.
pub(crate) const PROPERTY_REF_TYPE_INT: u8 = 1;
pub(crate) const PROPERTY_REF_TYPE_STRING: u8 = 2;
pub(crate) const PROPERTY_REF_TYPE_FLOAT: u8 = 3;
pub(crate) const PROPERTY_REF_TYPE_BOOL: u8 = 4;
pub(crate) const PROPERTY_REF_TYPE_FALSE: u8 = 5;
pub(crate) const PROPERTY_REF_TYPE_ARRAY: u8 = 6;

/// Acceptance class of an object-typed property cell; the class id sits above bit 16.
pub(crate) const PROPERTY_REF_TYPE_OBJECT: u8 = 7;
/// Acceptance flag of a nullable property: a `null` source is always accepted.
pub(crate) const PROPERTY_REF_NULLABLE: i64 = 1 << 8;
/// Acceptance flag of an object property whose declared type is an interface.
pub(crate) const PROPERTY_REF_INTERFACE: i64 = 1 << 9;

/// Acceptance class of a cell whose writes are converted by the declaration's coercion callback
/// instead of being checked by the store guard.
pub(crate) const PROPERTY_REF_TYPE_UNION: u8 = 8;

/// Class of a declared `mixed` property's cell. It accepts every write by itself, and is recorded
/// as a type source so that another property sharing the reference cannot convert what it holds.
pub(crate) const PROPERTY_REF_TYPE_MIXED: u8 = 9;

/// Returns true for a declaration whose reference cell converts writes as PHP does: a scalar,
/// nullable or not, or a union of several types.
pub(crate) fn property_cell_coerces(ty: &PhpType) -> bool {
    match property_cell_base(ty) {
        Some((base, _)) if matches!(
            base,
            PhpType::Int | PhpType::Str | PhpType::Float | PhpType::Bool | PhpType::False
        ) => true,
        // A boxed object or array slot converts too, so a refused write releases its source.
        _ => matches!(ty, PhpType::Union(_)) && ty.codegen_repr() == PhpType::Mixed
            && has_coercion_plan(ty),
    }
}

/// Returns true when every member of a declaration has a property coercion plan.
fn has_coercion_plan(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str
        | PhpType::Void | PhpType::Never | PhpType::Object(_) | PhpType::Array(_)
        | PhpType::AssocArray { .. } | PhpType::Iterable | PhpType::Mixed => true,
        PhpType::Union(members) => members.iter().all(has_coercion_plan),
        _ => false,
    }
}

/// Splits a declared property type into the single type a reference cell checks and whether it
/// also admits `null`. A bare `array` is one type although it lists both array layouts.
fn property_cell_base(ty: &PhpType) -> Option<(&PhpType, bool)> {
    let PhpType::Union(members) = ty else {
        return Some((ty, false));
    };
    let nullable = members.iter().any(|member| matches!(member, PhpType::Void));
    let mut others = members.iter().filter(|member| !matches!(member, PhpType::Void));
    let first = others.next()?;
    let arrays = |member: &PhpType| matches!(member, PhpType::Array(_) | PhpType::AssocArray { .. });
    others
        .all(|other| arrays(first) && arrays(other))
        .then_some((first, nullable))
}

/// Returns true when a property's reference cell can check every write of its declared type,
/// which is what lets a by-reference argument bind the property live.
pub(crate) fn property_cell_can_check(ty: &PhpType) -> bool {
    if property_cell_coerces(ty) {
        return true;
    }
    match property_cell_base(ty) {
        // A by-reference object parameter always takes a boxed cell. Only a nullable slot is
        // boxed too; a plain object slot holds the bare handle and keeps the copy.
        Some((PhpType::Object(class), nullable)) => {
            (nullable || matches!(ty, PhpType::Union(_))) && !class.is_empty()
        }
        Some((base, _)) => property_ref_type_code(base).is_some(),
        None => false,
    }
}

/// Returns the acceptance word stored in a property's reference cell.
///
/// `class_target` resolves a class or interface name to its runtime id and whether it names an
/// interface.
pub(crate) fn property_cell_code(
    ty: &PhpType,
    class_target: impl Fn(&str) -> Option<(u64, bool)>,
) -> Option<i64> {
    if property_cell_coerces(ty) {
        return Some(i64::from(PROPERTY_REF_TYPE_UNION));
    }
    let (base, nullable) = property_cell_base(ty)?;
    let code = match base {
        PhpType::Object(class) => {
            let (id, interface) = class_target(class.trim_start_matches('\\'))?;
            i64::from(PROPERTY_REF_TYPE_OBJECT)
                | if interface { PROPERTY_REF_INTERFACE } else { 0 }
                | ((id as i64) << 16)
        }
        _ => i64::from(property_ref_type_code(base)?),
    };
    Some(code | if nullable { PROPERTY_REF_NULLABLE } else { 0 })
}

/// Returns the runtime acceptance class for a property that supports typed-reference writes.
pub(crate) fn property_ref_type_code(ty: &PhpType) -> Option<u8> {
    if matches!(ty, PhpType::False) {
        return Some(PROPERTY_REF_TYPE_FALSE);
    }
    // A bare `array` declaration is the union of both array layouts.
    if matches!(ty, PhpType::Union(members) if !members.is_empty()
        && members.iter().all(|member| matches!(member, PhpType::Array(_) | PhpType::AssocArray { .. })))
    {
        return Some(PROPERTY_REF_TYPE_ARRAY);
    }
    Some(match ty.codegen_repr() {
        PhpType::Int | PhpType::Narrow(_) => PROPERTY_REF_TYPE_INT,
        PhpType::Str => PROPERTY_REF_TYPE_STRING,
        PhpType::Float => PROPERTY_REF_TYPE_FLOAT,
        PhpType::Bool => PROPERTY_REF_TYPE_BOOL,
        PhpType::Array(_) | PhpType::AssocArray { .. } => PROPERTY_REF_TYPE_ARRAY,
        _ => return None,
    })
}

/// Returns the scalar a descriptor invoker checks parameter `index` against: what
/// [`runtime_scalar_guard_param`] accepts, plus a by-reference `int`, `float`, `string` or `bool`,
/// whose boxed argument PHP also converts, or refuses, before binding it.
pub(crate) fn invoker_scalar_guard_param(
    sig: &crate::types::FunctionSig,
    index: usize,
) -> Option<&PhpType> {
    if let Some(declared) = runtime_scalar_guard_param(sig, index) {
        return Some(declared);
    }
    if !sig.ref_params.get(index).copied().unwrap_or(false)
        || !sig.declared_params.get(index).copied().unwrap_or(false)
    {
        return None;
    }
    let (_, declared) = sig.params.get(index)?;
    matches!(declared, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
        .then_some(declared)
}

/// Returns the declared scalar that a runtime-typed argument bound to parameter `index` is
/// checked against before the call, or `None` when PHP accepts any value there.
///
/// Only a by-value, non-variadic parameter declared exactly `int`, `float`, `string` or `bool`
/// qualifies: `?T`, unions and `mixed` accept `null`, and so does a parameter whose default is
/// `null` (PHP makes it implicitly nullable). EIR lowering emits the check only for such a
/// parameter and only for an argument the checker recorded through
/// [`runtime_scalar_guard_needed`].
pub(crate) fn runtime_scalar_guard_param(
    sig: &crate::types::FunctionSig,
    index: usize,
) -> Option<&PhpType> {
    if index >= crate::types::call_args::regular_param_count(sig)
        || !sig.declared_params.get(index).copied().unwrap_or(false)
        || sig.ref_params.get(index).copied().unwrap_or(false)
    {
        return None;
    }
    let (_, declared) = sig.params.get(index)?;
    let scalar_union = matches!(declared, PhpType::Union(members)
        if !members.is_empty()
            && members.iter().all(|member| matches!(
                member,
                PhpType::Int
                    | PhpType::Float
                    | PhpType::Str
                    | PhpType::Bool
                    | PhpType::False
                    | PhpType::Void
            )));
    if !matches!(
        declared,
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool
    ) && !scalar_union
    {
        return None;
    }
    if matches!(sig.defaults.get(index), Some(Some(default)) if matches!(default.kind, ExprKind::Null)) {
        return None;
    }
    Some(declared)
}

/// Returns whether an argument of static type `actual` can hold a value PHP rejects for a
/// declared scalar parameter, so the runtime check must run.
///
/// Coercive mode accepts every scalar; `strict_types=1` accepts the exact type, plus `int` for
/// `float`. Only `mixed` and unions reach a runtime decision: a concrete scalar is converted (or
/// rejected) at compile time, and a concrete non-scalar is already a checker error.
pub(crate) fn runtime_scalar_guard_needed(declared: &PhpType, actual: &PhpType, strict: bool) -> bool {
    // A scalar union is decided from the runtime value, even for a boxed `mixed` source.
    if matches!(declared, PhpType::Union(_)) {
        return matches!(actual, PhpType::Mixed | PhpType::Union(_));
    }
    match actual {
        PhpType::Mixed => true,
        PhpType::Union(members) => !members.iter().all(|member| {
            if strict {
                member == declared
                    || (*declared == PhpType::Float && *member == PhpType::Int)
                    || (*declared == PhpType::Bool && *member == PhpType::False)
            } else {
                matches!(
                    member,
                    PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False
                )
            }
        }),
        _ => false,
    }
}

/// Returns whether a property type can be written back from a boxed by-reference result.
///
/// Shared by the checker that authorizes a property place and the EIR rewrite that narrows
/// the reference cell back to the declared storage.
pub(crate) fn by_ref_property_writeback_supported(ty: &PhpType) -> bool {
    // Inspect the DECLARED type: a union or nullable property collapses to `Mixed` under
    // `codegen_repr`, but its write-back needs a runtime type dispatch the rewrite does not
    // implement. PHP's `array` contract is the one union the rewrite does support, because
    // both of its storage shapes stay inside the boxed container payload.
    if ty.is_php_array() {
        return true;
    }
    matches!(
        ty,
        PhpType::Object(_)
            | PhpType::Int
            | PhpType::Float
            | PhpType::Bool
            | PhpType::False
            | PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Union(_)
            | PhpType::Mixed
    )
}

/// Returns whether a declared by-reference parameter may receive a property of `property_ty`.
pub(crate) fn by_ref_property_storage_compatible(
    expected: &PhpType,
    property_ty: &PhpType,
) -> bool {
    if !by_ref_property_writeback_supported(expected)
        || !by_ref_property_writeback_supported(property_ty)
    {
        return false;
    }
    let expected = expected.codegen_repr();
    let property = property_ty.codegen_repr();
    match (expected, property) {
        (PhpType::Mixed, _) => true,
        (PhpType::Int, PhpType::Int)
        | (PhpType::Float, PhpType::Float)
        | (PhpType::Bool, PhpType::Bool)
        | (PhpType::Str, PhpType::Str)
        | (PhpType::Object(_), PhpType::Object(_)) => true,
        (PhpType::Array(_), PhpType::Array(_))
        | (PhpType::Array(_), PhpType::AssocArray { .. })
        | (PhpType::AssocArray { .. }, PhpType::Array(_))
        | (PhpType::AssocArray { .. }, PhpType::AssocArray { .. })
        | (PhpType::TaggedScalar, PhpType::TaggedScalar) => true,
        _ => false,
    }
}

/// Classifies how `expected` binds `arg` (whose inferred type is `actual`) under PHP's
/// default coercive parameter binding.
///
/// A `ParamBinding::Callable` result only says the string is *syntactically* a callable name;
/// whether it resolves to something invocable is decided by the caller against its own symbol
/// tables (the checker rejects an unresolvable name, so lowering never sees one).
///
/// Returns `ParamBinding::Rejected` whenever no PHP rule applies, leaving the caller's
/// existing type-mismatch diagnostic in charge.
pub(crate) fn classify_param_binding(
    expected: &PhpType,
    actual: &PhpType,
    arg: &Expr,
) -> ParamBinding {
    if expected == actual {
        return ParamBinding::Identity;
    }
    if *expected == PhpType::Callable {
        return classify_callable_string_binding(actual, arg);
    }
    // Compound guards can expose several scalar alternatives instead of an opaque Mixed.
    // A float member still needs the same explicit conversion as a standalone float.
    if expected.codegen_repr() == PhpType::Int
        && matches!(actual, PhpType::Union(members)
            if members.contains(&PhpType::Float)
                && members.iter().all(|member| matches!(member,
                    PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False)))
    {
        return classify_numeric_binding(expected, arg);
    }
    // A `mixed` or `object|null` argument reaches a class, interface, `object`, nullable
    // class or PHP `array` parameter unchanged; EIR lowering checks it at the call site.
    if crate::types::object_boundary::runtime_param_boundary(expected, actual).is_some() {
        return ParamBinding::ObjectGuard;
    }
    if matches!(actual, PhpType::Mixed)
        && matches!(expected, PhpType::Union(members)
            if !members.is_empty()
                && members.iter().all(|member| matches!(
                    member,
                    PhpType::Int
                        | PhpType::Float
                        | PhpType::Str
                        | PhpType::Bool
                        | PhpType::False
                        | PhpType::Void
                )))
    {
        return ParamBinding::NeedsRuntimeCheck(
            "a scalar-union parameter is checked from the boxed value at the call boundary"
                .to_string(),
        );
    }
    if let Some(binding) = classify_union_scalar_binding(expected, actual, arg) {
        return binding;
    }
    if let Some(binding) = classify_scalar_union_actual(expected, actual) {
        return binding;
    }
    // A union that names the declared class plus exactly one of `false`/`null` is accepted by
    // PHP at compile time; the call throws `TypeError` at runtime when the other alternative is
    // the one supplied. EIR lowering inserts that instance guard.
    if let PhpType::Object(expected_class) = expected {
        if matches!(actual, PhpType::Mixed) {
            return ParamBinding::ObjectGuard;
        }
        if let PhpType::Union(members) = actual {
            let expected_object = PhpType::Object(expected_class.clone());
            let has_expected = members.iter().filter(|member| **member == expected_object).count() == 1;
            let other = members
                .iter()
                .find(|member| **member != expected_object)
                .map(|member| matches!(member, PhpType::False | PhpType::Void));
            if has_expected && members.len() == 2 && other == Some(true) {
                return ParamBinding::ObjectGuard;
            }
        }
    }
    match (expected.codegen_repr(), actual.codegen_repr()) {
        // `string $s` accepts every other scalar. `(string)` is total for int, float and
        // bool, produces no PHP notice, and elephc's cast already matches PHP byte for byte
        // (including `(string)false === ""` and float precision).
        (PhpType::Str, PhpType::Int | PhpType::Float | PhpType::Bool) => {
            ParamBinding::Cast(CastType::String)
        }
        // `bool $b` accepts every other scalar; `(bool)` is total and notice-free.
        (PhpType::Bool, PhpType::Float | PhpType::Str) => ParamBinding::Cast(CastType::Bool),
        // `int $i` / `float $f` from a float or string is partial: PHP emits `Deprecated:` on a
        // lossy conversion and throws `TypeError` on a non-numeric string, NaN, INF or an
        // out-of-range float. Only a compile-time constant can be decided here.
        (PhpType::Int, PhpType::Float | PhpType::Str)
        | (PhpType::Float, PhpType::Str) => classify_numeric_binding(expected, arg),
        _ => ParamBinding::Rejected,
    }
}

/// Reports whether a union-like scalar declaration can accept one already-typed value in
/// `declare(strict_types=1)` mode.
///
/// Strict mode compares identities, not coercions: the sole widening PHP keeps is `int` to
/// `float`. A declaration that is not a scalar (or a union made only of scalars) keeps the
/// ordinary binding rules, so it always answers `true` here.
pub(crate) fn strict_member_accepts(expected: &PhpType, actual: &PhpType) -> bool {
    match expected {
        PhpType::Int => matches!(actual, PhpType::Int),
        PhpType::Float => matches!(actual, PhpType::Float | PhpType::Int),
        PhpType::Str => matches!(actual, PhpType::Str),
        // `false` is a subtype of `bool`; a `true` value is caught by lowering's runtime guard
        // when the declaration names the literal `false`.
        PhpType::Bool => matches!(actual, PhpType::Bool | PhpType::False),
        PhpType::False => matches!(actual, PhpType::False),
        PhpType::Void | PhpType::Never => matches!(actual, PhpType::Void | PhpType::Never),
        PhpType::Union(members) => members.iter().any(|member| strict_member_accepts(member, actual)),
        _ => true,
    }
}

/// Reports whether a declaration is a scalar or a union made only of scalars.
///
/// Only those declarations are compared by identity under `strict_types`; objects, arrays,
/// `mixed`, and mixed unions keep their ordinary runtime checks.
pub(crate) fn strict_scalar_declaration(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Bool
        | PhpType::False
        | PhpType::Void
        | PhpType::Never => true,
        PhpType::Union(members) => {
            !members.is_empty() && members.iter().all(strict_scalar_declaration)
        }
        _ => false,
    }
}

/// Reports why `declare(strict_types=1)` forbids binding `actual` to a declared `expected`
/// parameter, or `None` when PHP performs the binding in strict mode too.
///
/// PHP keeps exactly one implicit conversion under the directive — widening `int` to a declared
/// `float` — and throws `TypeError` for every other scalar pair, including the `bool`→`int`,
/// `int`→`string` and numeric-string→`int` conversions its coercive mode performs silently.
/// Verified against PHP 8.4.20 for the full 4x4 scalar matrix.
///
/// A union-valued argument is accepted: some runtime member may satisfy the declaration, and
/// EIR lowering inserts the guard that raises PHP's `TypeError` for the rejected one. Only a
/// union whose members are ALL rejected is a definite compile-time error.
///
/// Returns `None` for any pair involving a non-scalar declared type: strict mode does not change
/// how those bind, so the caller's normal compatibility rules stay in charge.
pub(crate) fn strict_param_binding_rejection(
    expected: &PhpType,
    actual: &PhpType,
) -> Option<String> {
    if !strict_scalar_declaration(expected) {
        return None;
    }
    let expected_name = crate::types::diagnostic_names::php_type_name(expected);
    let actual_name = crate::types::diagnostic_names::php_type_name(actual);
    let invalid_member = match actual {
        PhpType::Union(members) => {
            if members.iter().any(|member| strict_member_accepts(expected, member)) {
                return None;
            }
            members.first().unwrap_or(actual)
        }
        PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::False
        | PhpType::Void | PhpType::Never => {
            if strict_member_accepts(expected, actual) {
                return None;
            }
            actual
        }
        // An object never binds to a scalar declaration under strict mode, even when it is
        // `Stringable`: PHP rejects the call before the weak-mode string conversion.
        PhpType::Object(_) | PhpType::Callable | PhpType::Array(_) | PhpType::AssocArray { .. } => {
            actual
        }
        // `mixed` and resources are runtime-checked by their own guards.
        _ => return None,
    };
    let actual_name = if matches!(actual, PhpType::Union(_)) {
        crate::types::diagnostic_names::php_type_name(invalid_member)
    } else {
        actual_name
    };
    let cast = match expected {
        PhpType::Int => "add an explicit `(int)` cast at the call site",
        PhpType::Float => "add an explicit `(float)` cast at the call site",
        PhpType::Str => "add an explicit `(string)` cast at the call site",
        PhpType::Bool => "add an explicit `(bool)` cast at the call site",
        _ => "add an explicit cast at the call site",
    };
    Some(format!(
        "`declare(strict_types=1)` is active in this file, so PHP performs no conversion here \
         and throws `TypeError: ... must be of type {}, {} given`; {cast}",
        expected_name, actual_name
    ))
}

/// Classifies a string argument bound to a declared `callable` parameter.
///
/// PHP accepts `"function"` and `"Class::method"` strings as callables and resolves them when
/// the call runs. elephc resolves callables statically, so only a compile-time-known string is
/// bindable; anything else gets a named diagnostic instead of storage that cannot be invoked.
fn classify_callable_string_binding(actual: &PhpType, arg: &Expr) -> ParamBinding {
    if actual.codegen_repr() != PhpType::Str {
        return ParamBinding::Rejected;
    }
    let ExprKind::StringLiteral(name) = &arg.kind else {
        return ParamBinding::NeedsRuntimeCheck(
            "a callable string must be a compile-time constant here, because elephc resolves \
             callables statically; pass a first-class callable (`strtoupper(...)`), a closure, \
             or a literal function name"
                .to_string(),
        );
    };
    match callable_target_from_name(name) {
        Some(target) => ParamBinding::Callable(target),
        None => ParamBinding::TypeError(format!(
            "\"{}\" is not a valid callable name",
            name.escape_debug()
        )),
    }
}

/// Parses a PHP callable string into the equivalent first-class callable target.
///
/// `"Class::method"` becomes a static-method target and everything else a plain function
/// target, matching the split `crate::ir_lower` already performs for `call_user_func`
/// string callbacks. A leading `\` is dropped because a callable string is always
/// fully qualified in PHP. Returns `None` for a string that cannot name anything.
pub(crate) fn callable_target_from_name(name: &str) -> Option<CallableTarget> {
    let name = name.trim_start_matches('\\');
    if name.is_empty() {
        return None;
    }
    if let Some((class_name, method)) = name.rsplit_once("::") {
        let class_name = class_name.trim_start_matches('\\');
        if class_name.is_empty() || method.is_empty() || method.contains("::") {
            return None;
        }
        return Some(CallableTarget::StaticMethod {
            receiver: StaticReceiver::Named(Name::unqualified(class_name)),
            method: method.to_string(),
        });
    }
    Some(CallableTarget::Function(Name::unqualified(name)))
}

/// Applies PHP's weak-mode scalar coercion when the declared type is a union.
///
/// PHP checks each union member in declaration order and then runs the ordinary coercive
/// rules: a scalar binds a `string` member through PHP's total `(string)` cast. Members the
/// value already satisfies never reach this function, because `types_compatible` and
/// `type_accepts` are consulted first.
fn classify_union_scalar_binding(expected: &PhpType, actual: &PhpType, arg: &Expr) -> Option<ParamBinding> {
    let PhpType::Union(members) = expected else { return None };
    // A union that carries a container or object member (`array|string|null`) is not a
    // scalar declaration: coercing an int into its string member would accept a call PHP's
    // strict adapter rejects. Leave those unions to the ordinary compatibility rules.
    if !members.iter().all(|member| matches!(
        member,
        PhpType::Int
            | PhpType::Float
            | PhpType::Str
            | PhpType::Bool
            | PhpType::False
            | PhpType::Void
    )) {
        return None;
    }
    // An exact member is already the desired type; never coerce it toward another member.
    if members.contains(actual) {
        return None;
    }
    // PHP's union preference order is int, float, string, bool. Otherwise the first
    // coercible member wins.
    if members.contains(&PhpType::Int) {
        match actual {
            PhpType::Bool | PhpType::False => {
                return Some(ParamBinding::Cast(CastType::Int));
            }
            PhpType::Float | PhpType::Str => {
                return Some(classify_numeric_binding(&PhpType::Int, arg));
            }
            _ => {}
        }
    }
    if members.contains(&PhpType::Float) && *actual == PhpType::Int {
        return Some(ParamBinding::Cast(CastType::Float));
    }
    if members.contains(&PhpType::Str)
        && matches!(
            actual,
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False
        )
    {
        return Some(ParamBinding::Cast(CastType::String));
    }
    if members.contains(&PhpType::Bool) && matches!(actual, PhpType::Float | PhpType::Str) {
        return Some(ParamBinding::Cast(CastType::Bool));
    }
    None
}

/// Applies PHP's weak-mode coercion when the argument itself is a scalar union.
///
/// `file_get_contents()` and `finfo_open()` return `T|false`, and PHP's weak parameter binding
/// converts a runtime `false` into the declared scalar. The cast is total for the union below,
/// so the lowering can apply it without a runtime guard.
fn classify_scalar_union_actual(expected: &PhpType, actual: &PhpType) -> Option<ParamBinding> {
    let PhpType::Union(members) = actual else { return None };
    if members.is_empty() {
        return None;
    }
    let all_bind = |target: &PhpType| members.iter().all(|member| {
        member == target || matches!((target, member),
            (PhpType::Str, PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False)
            | (PhpType::Bool, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::False)
            | (PhpType::Int, PhpType::Bool | PhpType::False)
            | (PhpType::Float, PhpType::Int | PhpType::Bool | PhpType::False))
    });
    if matches!(expected, PhpType::Str | PhpType::Bool | PhpType::Int | PhpType::Float)
        && all_bind(expected)
    {
        let cast = match expected {
            PhpType::Str => CastType::String,
            PhpType::Bool => CastType::Bool,
            PhpType::Int => CastType::Int,
            PhpType::Float => CastType::Float,
            _ => unreachable!(),
        };
        return Some(ParamBinding::Cast(cast));
    }
    None
}

/// Classifies a float or string argument bound to an `int`/`float` parameter.
///
/// Only literals are decided: PHP's failure modes for this direction are a runtime
/// `Deprecated:` notice (lossy conversion) and a runtime `TypeError` (non-numeric string, NaN,
/// INF, out-of-range float), neither of which elephc can raise at a parameter boundary.
fn classify_numeric_binding(expected: &PhpType, arg: &Expr) -> ParamBinding {
    match (&expected.codegen_repr(), &arg.kind) {
        (PhpType::Int, ExprKind::FloatLiteral(value)) => const_float_to_int(*value),
        (PhpType::Int, ExprKind::StringLiteral(text)) => const_string_to_int(text),
        (PhpType::Float, ExprKind::StringLiteral(text)) => const_string_to_float(text),
        _ => ParamBinding::NeedsRuntimeCheck(
            "PHP coerces this at run time and signals failure with a `Deprecated:` notice or a \
             `TypeError`, which elephc cannot raise at a parameter boundary; add an explicit \
             cast at the call site"
                .to_string(),
        ),
    }
}

/// Applies PHP's float-to-int parameter coercion to a literal.
///
/// An integral, in-range float binds silently; a fractional one binds after PHP's
/// `Implicit conversion ... loses precision` deprecation; NaN, INF and out-of-range values
/// throw `TypeError`.
fn const_float_to_int(value: f64) -> ParamBinding {
    if !value.is_finite() || value < -(2f64.powi(63)) || value >= 2f64.powi(63) {
        return ParamBinding::TypeError(format!(
            "PHP throws `TypeError` for the float {} at an `int` parameter",
            php_float_text(value)
        ));
    }
    if value.fract() != 0.0 {
        return ParamBinding::Deprecated(format!(
            "PHP emits `Deprecated: Implicit conversion from float {} to int loses precision` \
             and passes {}",
            php_float_text(value),
            value.trunc() as i64
        ));
    }
    ParamBinding::Const(ExprKind::IntLiteral(value as i64))
}

/// Applies PHP's string-to-int parameter coercion to a literal.
///
/// A fully numeric integral string binds silently, a fully numeric fractional string binds
/// after PHP's float-string deprecation, and everything else — including a leading-numeric
/// string such as `"42abc"` — throws `TypeError`.
fn const_string_to_int(text: &str) -> ParamBinding {
    let Some(scan) = scan_php_numeric_string(text) else {
        return ParamBinding::TypeError(format!(
            "PHP throws `TypeError` for the non-numeric string \"{}\" at an `int` parameter",
            text.escape_debug()
        ));
    };
    if !scan.is_float {
        return match scan.text.parse::<i64>() {
            Ok(value) => ParamBinding::Const(ExprKind::IntLiteral(value)),
            // An integral spelling that overflows `i64` is a float to PHP, so it reaches the
            // same out-of-range `TypeError` as an oversized float literal.
            Err(_) => ParamBinding::TypeError(format!(
                "PHP throws `TypeError` for the out-of-range numeric string \"{}\" at an `int` \
                 parameter",
                text.escape_debug()
            )),
        };
    }
    let Ok(value) = scan.text.parse::<f64>() else {
        return ParamBinding::TypeError(format!(
            "PHP throws `TypeError` for the numeric string \"{}\" at an `int` parameter",
            text.escape_debug()
        ));
    };
    if value.fract() == 0.0 && value.is_finite() && value.abs() < 2f64.powi(63) {
        return ParamBinding::Const(ExprKind::IntLiteral(value as i64));
    }
    ParamBinding::Deprecated(format!(
        "PHP emits `Deprecated: Implicit conversion from float-string \"{}\" to int loses \
         precision`",
        text.escape_debug()
    ))
}

/// Applies PHP's string-to-float parameter coercion to a literal.
///
/// A fully numeric string binds silently; every other string throws `TypeError`.
fn const_string_to_float(text: &str) -> ParamBinding {
    match scan_php_numeric_string(text).and_then(|scan| scan.text.parse::<f64>().ok()) {
        Some(value) => ParamBinding::Const(ExprKind::FloatLiteral(value)),
        None => ParamBinding::TypeError(format!(
            "PHP throws `TypeError` for the non-numeric string \"{}\" at a `float` parameter",
            text.escape_debug()
        )),
    }
}

/// Scans a *fully* numeric string using PHP's numeric-string grammar, returning `None` when
/// trailing non-whitespace bytes remain.
///
/// Parameter binding only ever accepts fully numeric strings, so a leading-numeric string
/// like `"42abc"` returns `None` here and reaches PHP's `TypeError`. The grammar itself lives
/// in [`crate::numeric_string`], the single compile-time twin of the runtime
/// `__rt_php_num_scan` helper.
fn scan_php_numeric_string(value: &str) -> Option<NumericScan<'_>> {
    let scan = scan_numeric_prefix(value)?;
    scan.is_fully_numeric().then_some(scan)
}

/// Renders a float the way PHP spells it inside a diagnostic (`5.5`, `INF`, `NAN`).
fn php_float_text(value: f64) -> String {
    if value.is_nan() {
        return "NAN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() { "-INF" } else { "INF" }.to_string();
    }
    format!("{}", value)
}

/// Rewrites an argument whose parameter binding is decidable from its literal spelling alone,
/// before EIR lowering evaluates it.
///
/// A constant bound to `int`/`float` becomes the already-coerced literal. Callable-name strings
/// retain their spelling until argument lowering can preserve their non-object identity.
/// Scalar `(string)`/`(bool)` bindings are
/// applied to the lowered *value* instead (see `coerce_scalar_arg_to_param_storage`), because
/// they must also fire for runtime values whose type is only known after lowering.
///
/// Returns `None` when the argument needs no pre-lowering rewrite. The checker has already
/// rejected every binding this can produce that would not resolve, so lowering can apply the
/// rewrite unconditionally.
pub(crate) fn rewrite_literal_param_binding(expected: &PhpType, arg: &Expr) -> Option<Expr> {
    let actual = literal_php_type(&arg.kind)?;
    match classify_param_binding(expected, &actual, arg) {
        ParamBinding::Const(kind) => Some(Expr::new(kind, arg.span)),
        _ => None,
    }
}

/// Returns the PHP type of an argument whose type is fixed by its literal spelling.
///
/// Only the literals parameter binding can decide without inference are recognized; anything
/// else returns `None` so the caller falls back to a value-level binding after lowering.
fn literal_php_type(kind: &ExprKind) -> Option<PhpType> {
    match kind {
        ExprKind::StringLiteral(_) => Some(PhpType::Str),
        ExprKind::FloatLiteral(_) => Some(PhpType::Float),
        ExprKind::IntLiteral(_) => Some(PhpType::Int),
        ExprKind::BoolLiteral(_) => Some(PhpType::Bool),
        _ => None,
    }
}

/// Returns the explicit cast that implements a *value-level* scalar parameter binding.
///
/// `actual` is the lowered argument's codegen type, so this fires for runtime values as well
/// as literals. Returns `None` when no total scalar coercion applies.
///
/// The classifier is shared with the checker so the two cannot disagree; the placeholder
/// argument is inert because only the value-independent `ParamBinding::Cast` outcome is kept,
/// and every expression-sensitive outcome maps to `None` here.
pub(crate) fn scalar_param_cast(expected: &PhpType, actual: &PhpType) -> Option<CastType> {
    let placeholder = Expr::new(ExprKind::Null, crate::span::Span::dummy());
    match classify_param_binding(expected, actual, &placeholder) {
        ParamBinding::Cast(target) => Some(target),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a string-literal argument expression for the binding classifiers.
    fn string_arg(text: &str) -> Expr {
        Expr::new(
            ExprKind::StringLiteral(text.to_string()),
            crate::span::Span::dummy(),
        )
    }

    /// Verifies the numeric-string scanner matches PHP's `is_numeric()` for the spellings
    /// parameter binding depends on, including trailing whitespace and rejected garbage.
    #[test]
    fn numeric_string_scan_matches_php_is_numeric() {
        assert!(scan_php_numeric_string("42").is_some());
        assert!(scan_php_numeric_string(" 42 ").is_some());
        assert!(scan_php_numeric_string("-4.5").is_some());
        assert!(scan_php_numeric_string("1e3").is_some());
        assert!(scan_php_numeric_string("42abc").is_none());
        assert!(scan_php_numeric_string("abc").is_none());
        assert!(scan_php_numeric_string("0x1A").is_none());
        assert!(scan_php_numeric_string("1_000").is_none());
        assert!(scan_php_numeric_string("").is_none());
    }

    /// Verifies an integral numeric string binds to `int` as a literal while a fractional one
    /// is reported as PHP's deprecation and a non-numeric one as PHP's `TypeError`.
    #[test]
    fn string_to_int_binding_follows_php() {
        assert_eq!(
            const_string_to_int("42"),
            ParamBinding::Const(ExprKind::IntLiteral(42))
        );
        assert_eq!(
            const_string_to_int(" 42 "),
            ParamBinding::Const(ExprKind::IntLiteral(42))
        );
        assert!(matches!(
            const_string_to_int("4.5"),
            ParamBinding::Deprecated(_)
        ));
        assert!(matches!(
            const_string_to_int("42abc"),
            ParamBinding::TypeError(_)
        ));
    }

    /// Verifies float literals bind to `int` only when they are integral and in range.
    #[test]
    fn float_to_int_binding_follows_php() {
        assert_eq!(
            const_float_to_int(5.0),
            ParamBinding::Const(ExprKind::IntLiteral(5))
        );
        assert!(matches!(const_float_to_int(5.5), ParamBinding::Deprecated(_)));
        assert!(matches!(
            const_float_to_int(f64::NAN),
            ParamBinding::TypeError(_)
        ));
        assert!(matches!(
            const_float_to_int(1e20),
            ParamBinding::TypeError(_)
        ));
    }

    /// Verifies `"Class::method"` splits into a static-method target and a plain name into a
    /// function target, with a leading `\` dropped.
    #[test]
    fn callable_strings_split_into_targets() {
        assert!(matches!(
            callable_target_from_name("strtoupper"),
            Some(CallableTarget::Function(_))
        ));
        assert!(matches!(
            callable_target_from_name("\\strtoupper"),
            Some(CallableTarget::Function(_))
        ));
        assert!(matches!(
            callable_target_from_name("Formatter::wrap"),
            Some(CallableTarget::StaticMethod { .. })
        ));
        assert!(callable_target_from_name("").is_none());
        assert!(callable_target_from_name("::wrap").is_none());
    }

    /// Verifies a non-literal callable argument is reported as needing a runtime check rather
    /// than being silently accepted into a callable slot that cannot be invoked.
    #[test]
    fn runtime_callable_string_is_not_bindable() {
        let arg = Expr::new(
            ExprKind::Variable("f".to_string()),
            crate::span::Span::dummy(),
        );
        let binding = classify_param_binding(&PhpType::Callable, &PhpType::Str, &arg);
        assert!(matches!(binding, ParamBinding::NeedsRuntimeCheck(_)));
    }

    /// Verifies the lowering-facing cast helper sees the same union preference.
    #[test]
    fn scalar_param_cast_union_prefers_int() {
        assert_eq!(
            scalar_param_cast(&PhpType::Union(vec![PhpType::Str, PhpType::Int]), &PhpType::Bool),
            Some(CastType::Int)
        );
    }

    /// Verifies `string|false` binds to a `string` parameter through PHP's total weak-mode
    /// cast, as `file_get_contents()` results do in the fileinfo PHPT corpus.
    #[test]
    fn scalar_union_actual_binds_declared_scalar() {
        let arg = Expr::new(ExprKind::Variable("value".to_string()), crate::span::Span::dummy());
        let union = PhpType::Union(vec![PhpType::Str, PhpType::False]);
        assert_eq!(
            classify_param_binding(&PhpType::Str, &union, &arg),
            ParamBinding::Cast(CastType::String)
        );
        let union = PhpType::Union(vec![PhpType::Int, PhpType::False]);
        assert_eq!(
            classify_param_binding(&PhpType::Int, &union, &arg),
            ParamBinding::Cast(CastType::Int)
        );
    }

    /// Verifies union coercion follows PHP's int, float, string, bool preference order
    /// instead of the order members happen to be declared in.
    #[test]
    fn union_scalar_preference_matches_php() {
        let arg = Expr::new(ExprKind::Variable("value".to_string()), crate::span::Span::dummy());
        let int_or_string = PhpType::Union(vec![PhpType::Str, PhpType::Int]);
        assert_eq!(
            classify_param_binding(&int_or_string, &PhpType::Bool, &arg),
            ParamBinding::Cast(CastType::Int)
        );
        // `false` is a subtype of `bool` for PHP's weak preference order.
        assert_eq!(
            classify_param_binding(&int_or_string, &PhpType::False, &arg),
            ParamBinding::Cast(CastType::Int)
        );
        assert_eq!(
            scalar_param_cast(&int_or_string, &PhpType::False),
            Some(CastType::Int)
        );
        let float_or_string = PhpType::Union(vec![PhpType::Str, PhpType::Float]);
        assert_eq!(
            classify_param_binding(&float_or_string, &PhpType::Int, &arg),
            ParamBinding::Cast(CastType::Float)
        );
        let nullable = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
        assert_eq!(
            classify_param_binding(&nullable, &PhpType::Int, &arg),
            ParamBinding::Cast(CastType::String)
        );
    }

    /// Verifies PHP's weak mode coerces a scalar into a `?string` union member, as `finfo_open`
    /// does for an integer or float magic database name.
    #[test]
    fn scalar_binds_nullable_string_union() {
        let arg = Expr::new(ExprKind::IntLiteral(123), crate::span::Span::dummy());
        let nullable = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
        assert_eq!(
            classify_param_binding(&nullable, &PhpType::Int, &arg),
            ParamBinding::Cast(CastType::String)
        );
        let nullable = PhpType::Union(vec![PhpType::Str, PhpType::Void]);
        assert_eq!(
            classify_param_binding(&nullable, &PhpType::Float, &arg),
            ParamBinding::Cast(CastType::String)
        );
    }

    /// Verifies `declare(strict_types=1)` keeps only the `int`→`float` widening across the full
    /// 4x4 scalar matrix, matching PHP 8.4.20's accept/reject table.
    #[test]
    fn strict_types_keeps_only_the_int_to_float_widening() {
        let scalars = [
            PhpType::Int,
            PhpType::Float,
            PhpType::Str,
            PhpType::Bool,
        ];
        for expected in &scalars {
            for actual in &scalars {
                let accepted = strict_param_binding_rejection(expected, actual).is_none();
                let should_accept = expected == actual
                    || (*expected == PhpType::Float && *actual == PhpType::Int);
                assert_eq!(
                    accepted, should_accept,
                    "strict binding of {:?} into {:?}",
                    actual, expected
                );
            }
        }
    }

    /// Verifies strict mode identity-checks scalar unions while leaving every non-scalar
    /// declaration (and mixed unions) on its existing acceptance rules.
    #[test]
    fn strict_types_checks_scalar_unions_and_ignores_mixed_declarations() {
        assert!(strict_param_binding_rejection(&PhpType::Mixed, &PhpType::Int).is_none());
        assert!(strict_param_binding_rejection(&PhpType::Int, &PhpType::Mixed).is_none());
        assert!(strict_param_binding_rejection(&PhpType::Callable, &PhpType::Str).is_none());
        assert!(strict_param_binding_rejection(
            &PhpType::Array(Box::new(PhpType::Int)),
            &PhpType::Str
        )
        .is_none());
        // A definite scalar outside a scalar-only union is rejected: PHP coerces neither
        // `bool` to `int` nor `bool` to `string` under `strict_types`.
        assert!(strict_param_binding_rejection(
            &PhpType::Union(vec![PhpType::Int, PhpType::Str]),
            &PhpType::Bool
        )
        .is_some());
        // A union that also names a non-scalar keeps its ordinary object/array binding rules.
        assert!(strict_param_binding_rejection(
            &PhpType::Union(vec![PhpType::Int, PhpType::Object("Marker".to_string())]),
            &PhpType::Bool
        )
        .is_none());
        // `false` is a subtype of `bool`, not a distinct scalar for binding purposes.
        assert!(strict_param_binding_rejection(&PhpType::Bool, &PhpType::False).is_none());
    }

    /// Verifies the strict diagnostic names PHP's `TypeError` types and suggests the cast that
    /// makes the call legal, so the message is actionable rather than just a refusal.
    #[test]
    fn strict_types_diagnostic_names_the_php_type_error() {
        let detail = strict_param_binding_rejection(&PhpType::Int, &PhpType::Str)
            .expect("string into int is rejected under strict_types");
        assert!(detail.contains("declare(strict_types=1)"), "{}", detail);
        assert!(detail.contains("must be of type int, string given"), "{}", detail);
        assert!(detail.contains("`(int)` cast"), "{}", detail);
    }

    /// Verifies Mixed and exact `Class|false` / `Class|null` unions earn the runtime object guard.
    #[test]
    fn object_union_binding_requires_the_declared_class_plus_false_or_null() {
        let arg = Expr::new(
            ExprKind::Variable("value".to_string()),
            crate::span::Span::dummy(),
        );
        let class = PhpType::Object("Marker".to_string());
        assert_eq!(
            classify_param_binding(&class, &PhpType::Mixed, &arg),
            ParamBinding::ObjectGuard
        );
        assert_eq!(
            classify_param_binding(
                &class,
                &PhpType::Union(vec![class.clone(), PhpType::False]),
                &arg,
            ),
            ParamBinding::ObjectGuard
        );
        assert_eq!(
            classify_param_binding(
                &class,
                &PhpType::Union(vec![PhpType::Void, class.clone()]),
                &arg,
            ),
            ParamBinding::ObjectGuard
        );
        for rejected in [
            PhpType::Union(vec![class.clone(), PhpType::Int]),
            PhpType::Union(vec![PhpType::Object("Other".to_string()), PhpType::False]),
            PhpType::Union(vec![class.clone(), PhpType::False, PhpType::Void]),
        ] {
            assert!(
                matches!(
                    classify_param_binding(&class, &rejected, &arg),
                    ParamBinding::Rejected
                ),
                "{rejected:?}"
            );
        }
    }

    /// Verifies a scalar bound to `string` becomes an explicit `(string)` cast, which is the
    /// conversion elephc already implements PHP-exactly.
    #[test]
    fn scalar_to_string_binding_uses_the_cast() {
        let arg = Expr::new(ExprKind::IntLiteral(42), crate::span::Span::dummy());
        assert_eq!(
            classify_param_binding(&PhpType::Str, &PhpType::Int, &arg),
            ParamBinding::Cast(CastType::String)
        );
        assert_eq!(
            classify_param_binding(&PhpType::Bool, &PhpType::Str, &string_arg("a")),
            ParamBinding::Cast(CastType::Bool)
        );
    }
}
