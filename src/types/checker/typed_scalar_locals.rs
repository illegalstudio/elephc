//! Purpose:
//! Binds a value stored into a declared `int`, `float`, `string` or `bool` local with PHP's
//! parameter rule, and records the stores EIR lowering must check at run time.
//!
//! Called from:
//! - `stmt_check::assignments::locals::check_typed_assign` (the declaration).
//! - `stmt_check::assignments::locals::check_assign_value_type` (a later `$t = ...`).
//! - Increment and decrement inference, for a declared scalar local's `++`/`--`.
//!
//! Key details:
//! - A store binds like an argument to a parameter of the declared type. Coercive mode takes
//!   the total conversions (`int` to `float`, a scalar to `string` or `bool`, `bool` to `int`)
//!   and decides a literal now (`int $t = "42"` stores `42`); a fallible conversion of any
//!   other value (a `string` or `float` into `int`, a `string` into `float`) needs a cast, as
//!   for an argument. `declare(strict_types=1)` takes the exact type, plus `int` for `float`.
//! - A `mixed` or union value is checked at run time when the rule needs it: its span joins
//!   `scalar_guard_arg_sites`, which lowering turns into a `ScalarParamGuard` throwing
//!   `TypeError: Typed local $t expects T`, and which keeps the store observable to the AST
//!   optimizer and the exception summaries.
//! - The local keeps its declared type: the caller merges the store as that type.
//! - It applies while the binding still holds its declared scalar (`declared_scalar_binding`).
//!   Each store's decision is recorded in `CheckResult::typed_scalar_store_sites`, which
//!   lowering reads (`LoweringContext::declared_scalar_store`). Nullable and union typed
//!   locals and generic contracts (`array<int>`) keep their own rules.

use crate::errors::CompileError;
use crate::parser::ast::Expr;
use crate::span::Span;
use crate::types::param_binding::{
    classify_param_binding, runtime_scalar_guard_needed, strict_param_binding_rejection,
    ParamBinding,
};
use crate::types::{PhpType, TypeEnv};

use super::Checker;

/// Returns whether a store into a local declared `ty` binds with the scalar parameter rule.
pub(crate) fn binds_like_scalar_param(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool)
}

/// Returns whether coercive mode converts `actual` to `declared` exactly, with no notice.
///
/// These are the conversions `classify_param_binding` leaves to the ordinary compatibility
/// rules (`Checker::types_compatible`), without the `null` those rules let through: PHP
/// refuses `null` for a non-nullable parameter.
fn total_scalar_conversion(declared: &PhpType, actual: &PhpType) -> bool {
    matches!(
        (declared, actual),
        (PhpType::Float, PhpType::Int | PhpType::Bool | PhpType::False)
            | (PhpType::Int, PhpType::Bool | PhpType::False)
            | (PhpType::Bool, PhpType::Int)
            | (_, PhpType::Never)
    )
}

/// Returns the cast a program writes to store a value the binding refuses.
fn explicit_cast(declared: &PhpType) -> &'static str {
    match declared {
        PhpType::Int => "(int)",
        PhpType::Float => "(float)",
        PhpType::Str => "(string)",
        _ => "(bool)",
    }
}

impl Checker {
    /// Returns the scalar a store into `$name` binds to: its `int`, `float`, `string` or `bool`
    /// declaration while the binding still holds that type in ordinary storage, or `None`.
    pub(crate) fn declared_scalar_binding(&self, name: &str, env: &TypeEnv) -> Option<PhpType> {
        let declared = self.typed_local_names.get(name)?;
        if !binds_like_scalar_param(declared) || self.mixed_storage_locals.contains(name) {
            return None;
        }
        (env.get(name)?.codegen_repr() == *declared).then(|| declared.clone())
    }

    /// Returns the scalar payload of the raw reference cell that the `static` `$name` owns, or
    /// `None` when it is stored inline or boxed (`types::static_local_references`).
    pub(crate) fn exact_static_payload(&self, name: &str) -> Option<PhpType> {
        self.referenced_static_locals.get(name).filter(|ty| binds_like_scalar_param(ty)).cloned()
    }

    /// Refuses a store that would change the type of a `static` with a raw reference cell.
    ///
    /// Unlike a declared local, PHP gives such a variable no type: `$s = 5` must leave an `int`,
    /// which the cell cannot hold, so the store is refused instead of converted. Integer
    /// arithmetic is accepted and throws if it overflows, as in a declared `int` local.
    ///
    /// # Errors
    /// Returns the refusal, which names the reason and the declaration that lifts it.
    pub(crate) fn require_exact_static_store(
        &mut self,
        name: &str,
        payload: &PhpType,
        actual: &PhpType,
        value: &Expr,
        span: Span,
        env: &TypeEnv,
    ) -> Result<(), CompileError> {
        if self.exact_static_payload(name).is_none()
            || actual == payload
            || (*payload == PhpType::Bool && *actual == PhpType::False)
            || (*payload == PhpType::Int && self.static_store_is_integer_arithmetic(value, env))
        {
            return Ok(());
        }
        Err(CompileError::new(
            span,
            &format!(
                "Type error: cannot reassign ${name} from {payload} to {actual}; the static \
                 ${name} is passed to a by-reference parameter of type `{payload}`, which reads \
                 and writes a raw `{payload}`, so every value stored in it must have that type. \
                 Declare the parameter `mixed`, or add an explicit `{}` cast",
                explicit_cast(payload)
            ),
        ))
    }

    /// Checks a store of `value` (of type `actual`) into `$name`, declared `declared`, with the
    /// scalar parameter rule, recording it for the run-time check when the rule needs one.
    ///
    /// `initializing` selects the declaration's diagnostic over the reassignment's.
    ///
    /// # Errors
    /// Returns the refusal a parameter of the declared type would give the same argument: a
    /// `strict_types` mismatch, a literal PHP refuses or deprecates, or a value whose fallible
    /// conversion needs an explicit cast.
    pub(crate) fn bind_declared_scalar_local(
        &mut self,
        name: &str,
        declared: &PhpType,
        actual: &PhpType,
        value: &Expr,
        span: Span,
        initializing: bool,
    ) -> Result<(), CompileError> {
        if declared == actual {
            return Ok(());
        }
        let refusal = |detail: &str| {
            let head = if initializing {
                format!("Type error: cannot initialize ${name} as {declared} with {actual}")
            } else {
                format!("Type error: cannot reassign ${name} from {declared} to {actual}")
            };
            CompileError::new(span, &format!("{head}; a typed local binds like a parameter: {detail}"))
        };
        if self.strict_types && strict_param_binding_rejection(declared, actual).is_some() {
            return Err(refusal(&format!(
                "`declare(strict_types=1)` is active in this file, so PHP performs no conversion \
                 here and the store throws `TypeError: Typed local ${name} expects {declared}`; \
                 add an explicit `{}` cast",
                explicit_cast(declared)
            )));
        }
        // A parameter accepts `int|float` and keeps the integer payload, but a declared `int`
        // local binds the float member too: out of range it throws, fractional it deprecates.
        let float_into_int = *declared == PhpType::Int
            && matches!(actual, PhpType::Union(members) if members.contains(&PhpType::Float));
        if (runtime_scalar_guard_needed(declared, actual, self.strict_types) || float_into_int)
            && value.span.identifies_a_node()
        {
            self.record_scalar_guard_arg_site(value.span);
        }
        let accepted = self.type_accepts(declared, actual) || total_scalar_conversion(declared, actual);
        match classify_param_binding(declared, actual, value) {
            ParamBinding::Identity | ParamBinding::Cast(_) | ParamBinding::Const(_) => Ok(()),
            ParamBinding::Deprecated(detail) | ParamBinding::TypeError(detail) => Err(refusal(&detail)),
            _ if accepted => Ok(()),
            _ if *actual == PhpType::Void => Err(refusal(&format!(
                "PHP throws `TypeError` for `null` at a non-nullable declaration; declare the \
                 local `?{declared}` to allow it"
            ))),
            _ => Err(refusal(&format!(
                "PHP converts this value only at run time, with a `Deprecated:` notice or a \
                 `TypeError` when it cannot; add an explicit `{}` cast",
                explicit_cast(declared)
            ))),
        }
    }

    /// Records whether the store of the value at `site` into `$name` binds to `declared`, for
    /// EIR lowering (`CheckResult::typed_scalar_store_sites`). The latest walk of the store
    /// decides, so a site a re-check no longer binds is dropped.
    pub(crate) fn record_declared_scalar_store(&mut self, name: &str, site: Span, declared: Option<PhpType>) {
        if !site.identifies_a_node() {
            return;
        }
        let key = (name.to_string(), site);
        match declared {
            Some(declared) => { self.typed_scalar_store_sites.insert(key, declared); }
            None => { self.typed_scalar_store_sites.remove(&key); }
        }
    }

    /// Records a declared scalar local's `++`/`--`, whose result binds back to the declared
    /// type instead of retyping the local, and returns whether `$name` is one.
    ///
    /// An `int` step's overflow binds like an `int` parameter; a `string` step's numeric
    /// result (`"9"++` is `int(10)`) converts to `string`, or under `strict_types` throws. Those
    /// steps join `scalar_guard_arg_sites`, so the AST optimizer and the exception summaries see
    /// the `TypeError` they may raise. A `float` step stays a float and a `bool` step changes
    /// nothing, so neither can throw.
    pub(crate) fn record_declared_scalar_step(&mut self, name: &str, span: Span, env: &TypeEnv) -> bool {
        let declared = self.declared_scalar_binding(name, env);
        let may_throw = match &declared {
            Some(PhpType::Int) => true,
            Some(PhpType::Str) => self.strict_types,
            _ => false,
        };
        let binds = declared.is_some();
        self.record_declared_scalar_store(name, span, declared);
        if may_throw && span.identifies_a_node() {
            self.record_scalar_guard_arg_site(span);
        }
        binds
    }
}
