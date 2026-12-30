//! Purpose:
//! Defines function signature metadata for user functions, builtins, closures, and callable aliases.
//! Stores parameter names, defaults, variadics, by-reference behavior, and return contracts used by call planning.
//!
//! Called from:
//! - `crate::types::checker::functions`
//! - `crate::types::call_args`
//!
//! Key details:
//! - Builtin signatures must match PHP so named arguments, first-class callables, and mutation semantics stay coherent.

pub use elephc_core::builtin_semantics::{variadic_param_index, variadic_storage_accepts_named_entries};
pub use elephc_core::builtin_semantics::FunctionSig;
use elephc_chopper::syntax::parser::ast::{Expr, ExprKind, TypeExpr};

use crate::value_model::PhpType;

/// Recursion bound shared by compact native-default metadata producers.
pub const COMPACT_NATIVE_DEFAULT_MAX_DEPTH: usize = 16;

/// Returns whether a finite literal default exceeds compact metadata's recursion bound.
pub fn literal_default_exceeds_compact_depth(expr: &Expr) -> bool {
    /// Recursively checks literal-default nesting against the compact native metadata depth bound.
    fn exceeds(expr: &Expr, depth: usize) -> bool {
        if depth > COMPACT_NATIVE_DEFAULT_MAX_DEPTH {
            return true;
        }
        match &expr.kind {
            ExprKind::ArrayLiteral(items) => items.iter().any(|item| exceeds(item, depth + 1)),
            ExprKind::ArrayLiteralAssoc(items) => items.iter().any(|(key, value)| {
                exceeds(key, depth + 1) || exceeds(value, depth + 1)
            }),
            _ => false,
        }
    }
    exceeds(expr, 0)
}


pub use elephc_core::builtin_semantics::callable_wrapper_sig;

/// The storage contract a variadic collector needs when a callable DESCRIPTOR may fill it.
///
/// A descriptor container holds exactly the arguments PHP supplied, names included, and the
/// invoker's tail collector copies every unconsumed name into an associative hash. The callee
/// therefore has to read its variadic parameter through the runtime heap kind instead of as
/// static indexed storage, which is exactly what `array<mixed>` means to the backend: a
/// Mixed-element indexed array may carry runtime-promoted hash storage, so its iteration
/// dispatches on the heap kind (`crate::codegen::lower_inst::iterators`) and its release walks
/// hash entries when that is what the block holds (`__rt_decref_array`).
///
/// `array<mixed>` rather than the `iterable` marker a direct unknown-named call installs: that
/// marker has its own runtime shape, and a variadic body is ordinary PHP that may still call
/// `count($rest)` or index it, neither of which accepts `iterable`. Both shapes iterate the same
/// way, and `array<mixed>` is also what `callable_wrapper_sig` already publishes to callers, so
/// the promoted callee and its descriptor agree by construction.
pub fn descriptor_variadic_container() -> PhpType {
    PhpType::Array(Box::new(PhpType::Mixed))
}

/// The parameter slot `sig`'s variadic collector occupies, when it declares one.
///
/// `int ...$xs` is stored as ONE parameter whose type describes the COLLECTION, so promoting the
/// collection to [`descriptor_variadic_container`] would erase `int` if the element contract were
/// only ever re-derived from that storage. It is not: the declaration's own element type syntax
/// is kept in `param_type_exprs` at the collector's slot (see
/// `crate::types::checker::functions::resolution::signature`, which chains `decl.variadic_type`
/// there), and `declared_params` records that the source actually wrote one. Direct-call
/// validation resolves THAT, so a promoted callee still rejects `f("x")` on `int ...$xs`.
///
/// Returns `None` for an undeclared collector, which has no source contract to preserve.
pub fn variadic_source_element_type_expr(sig: &FunctionSig) -> Option<&TypeExpr> {
    let index = variadic_param_index(sig)?;
    if !sig.declared_params.get(index).copied().unwrap_or(false) {
        return None;
    }
    sig.param_type_exprs.get(index)?.as_ref()
}

/// Returns whether `sig`'s variadic collector still carries a shape no descriptor can fill.
///
/// A variadic starts out as `array<int>` (the compiler-wide untyped fallback) or as the declared
/// `array<T>` of an `int ...$xs`, and NEITHER can hold the named entry a descriptor invocation
/// may deliver. A body compiled for one of them reads an associative tail's hash header as
/// indexed storage (entry count as the length, the insertion-order head slot as element 0) and
/// releases it as an indexed array, which leaks every persisted string key. Promoting it to
/// [`descriptor_variadic_container`] is what keeps the callee and the invoker on one container
/// contract.
///
/// A DECLARED collector is promoted just like an undeclared one, because PHP lets a named
/// argument reach `int ...$xs` exactly as it reaches `...$xs`; only the STORAGE moves, and
/// [`variadic_source_element_type_expr`] keeps the `int` that direct calls are checked against.
///
/// A by-reference variadic is excluded: its elements are already `Mixed` cells, so its storage is
/// the descriptor container by construction and the guard below would answer `false` anyway. It
/// is spelled out so the exclusion is a decision rather than a coincidence.
pub fn variadic_needs_descriptor_container(sig: &FunctionSig) -> bool {
    let Some(index) = variadic_param_index(sig) else {
        return false;
    };
    if sig.ref_params.get(index).copied().unwrap_or(false) {
        return false;
    }
    match &sig.params[index].1 {
        PhpType::Array(elem) => elem.codegen_repr() != PhpType::Mixed,
        // The `iterable` marker has its own heap-kind-dispatched runtime shape, and any other
        // spelling is not a collector this contract knows how to move.
        _ => false,
    }
}

/// Moves `sig`'s variadic collector onto the descriptor container, reporting whether it moved.
///
/// The ONE mutation in this contract. `declared_params`, `ref_params`, `param_type_exprs` and
/// `defaults` are left untouched on purpose: they carry the source contract, and only the
/// storage is a transport decision. Idempotent, so a second descriptor for the same callable
/// reports `false` and nothing downstream re-resolves.
pub fn promote_variadic_to_descriptor_container(sig: &mut FunctionSig) -> bool {
    if !variadic_needs_descriptor_container(sig) {
        return false;
    }
    let Some(index) = variadic_param_index(sig) else {
        return false;
    };
    sig.params[index].1 = descriptor_variadic_container();
    true
}

/// Looks up a builtin function's canonical call signature.
///
/// Consults the builtin registry first, then the explicitly enumerated
/// compiler-resident language constructs. Returns `None` for untracked or
/// user-defined functions.
///
/// Called from:
/// - type checker builtin validation
/// - first-class callable builtin sig construction
/// - optimizer effect modeling for builtins
pub fn builtin_call_sig(name: &str) -> Option<FunctionSig> {
    elephc_core::builtin_semantics::builtin_call_sig(name)
}

/// Returns the signature used when a builtin is accessed as a first-class callable.
///
/// The registry-derived signature is the single source used by direct and
/// first-class callable planning.
///
/// Called from:
/// - first-class callable lowering for builtin references
///
/// A compiler-only builtin is never a PHP callable: PHP code naming it means a user function
/// of that name, if the program declares one, so it has no builtin callable signature.
pub fn first_class_callable_builtin_sig(name: &str) -> Option<FunctionSig> {
    if crate::hooks::compiler_only_builtin::get()(name) {
        return None;
    }
    crate::hooks::builtin_registry_first_class_callable_sig::get()(name)
}


/// Returns the shared one-parameter contract for Closure::fromCallable planning.
pub fn closure_factory_signature() -> FunctionSig {
    let mut sig = crate::hooks::builtin_registry_function_sig::get()("__elephc_normalize_callable")
        .expect("the internal callable normalizer is registered");
    sig.params[0].0 = "callback".to_string();
    sig
}
