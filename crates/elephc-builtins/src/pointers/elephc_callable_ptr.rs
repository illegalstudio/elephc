//! Purpose:
//! Home of the internal `__elephc_callable_ptr` builtin: it reinterprets a
//! closure / first-class callable value as the raw pointer to its 64-byte callable
//! descriptor. This is the PHP-prelude half of the PDO Tier-D "decompose-at-PHP"
//! callback design: a `callable` is broken into (descriptor pointer, adapter
//! address) so that no bridge extern ever declares a `callable` parameter.
//!
//! Called from:
//! - The builtin registry (declaration), the type checker (check hook), and the EIR
//!   backend (lower hook), all via `crate::registry`.
//! - The PDO prelude driver methods (`Pdo\Sqlite::createCollation`, and later
//!   `createFunction` / `createAggregate`).
//!
//! Key details:
//! - `internal: true` keeps it out of PHP-visible catalogs and the parity gate while
//!   remaining callable through `registry::is_supported`.
//! - `check` returns `PhpType::Pointer(None)`; the runtime value of a closure /
//!   first-class callable already IS its descriptor pointer, so lowering is a bare
//!   identity load guarded against string / array callables (whose value is a PHP
//!   string, not a descriptor).

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use crate::semantics::{
    internal_eir_semantics, BuiltinLoweringContext, BuiltinResultOwnership,
    LoweredBuiltinValue, NormalizedBuiltinCall,
};
use elephc_ir::{Effects, Op};
use elephc_core::value_model::PhpType;

builtin! {
    contract: "__elephc_callable_ptr",
    check: check,
    semantics: internal_eir_semantics(lower, Effects::PURE, BuiltinResultOwnership::NonHeap),
}

/// Infers the argument type and returns `PhpType::Pointer(None)`.
///
/// The static callable kind (closure / first-class vs string / array) is not carried
/// by `PhpType::Callable`, so the string / array rejection happens at lowering where
/// the value's codegen type is available. The registry's `check_arity` enforces the
/// single-argument arity.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    cx.checker.infer_type(&cx.args[0], cx.env)?;
    Ok(PhpType::Pointer(None))
}

/// Lowers a normalized callable value to the dedicated descriptor-pointer EIR primitive.
fn lower(
    ctx: &mut dyn BuiltinLoweringContext,
    call: &NormalizedBuiltinCall<'_>,
) -> Result<LoweredBuiltinValue, crate::semantics::BuiltinLoweringError> {
    Ok(ctx.emit_value(
        Op::CallablePtr,
        vec![call.operand(0)?],
        None,
        call.result_type.clone(),
        Op::CallablePtr.default_effects(),
        Some(call.span),
    ))
}
