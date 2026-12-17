//! Purpose:
//! Builds inline descriptor wrappers for runtime builtin and extern calls.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.
//! - Descriptor invokers bind raw user arguments; the hidden argc/count prefixes are
//!   synthesized inside the invoker body, never passed by the caller.
//! - Hidden invocation profiles preserve weak legacy scope ids and encode strict scope as -id-3.
//! - A builtin wrapper raises the builtin's active contract deprecation at its entry, so
//!   every dynamic call form reports it; the eval bridge registers a variant that leaves it
//!   to Magician.

use super::*;

/// Emits a descriptor invoker inline and branches around its global entry body.
pub(super) fn emit_runtime_callable_invoker_inline(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
) -> String {
    emit_runtime_callable_invoker_with_string_owner(ctx, sig, captures, false, false)
}

/// Returns whether a wrapper over `strval` converts a gradual operand into its own detached copy.
///
/// `Cast` to string of a `Mixed`, union or object operand always allocates a fresh heap string
/// (the same `value_is_owning_mixed_string_cast` fact the AST lowering releases after use). A
/// string operand is the identity cast and stays borrowed, so only the gradual signature owns.
pub(in crate::codegen::lower_inst) fn builtin_wrapper_string_cast_is_owning(
    name: &str,
    sig: &FunctionSig,
) -> bool {
    name.eq_ignore_ascii_case("strval")
        && sig.return_type.codegen_repr() == PhpType::Str
        && sig.params.first().is_some_and(|(_, ty)| {
            matches!(
                ty.codegen_repr(),
                PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_)
            )
        })
}

/// Emits a builtin invoker with mbstring's runtime argument boundary when required.
pub(super) fn emit_runtime_builtin_invoker_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
) -> String {
    let operation = crate::builtins::registry::lookup(name).and_then(|definition| {
        if let crate::builtins::semantics::BuiltinRuntimeFunctions::One(target) =
            definition.spec.semantics.runtime_functions
        {
            target.mbstring_operation()
        } else {
            None
        }
    });
    let Some(operation) = operation else {
        // A transform that persists its result (`strtoupper`) must not be copied again here; the
        // `strval` wrapper over a gradual operand owns its detached cast as well. Either way the
        // invoker takes the string over instead of leaving the original behind, one block per
        // call through `$callable = 'strtoupper'; $callable($s)`.
        let owns_string_return = sig.return_type.codegen_repr() == PhpType::Str
            && (super::builtin_returns_owned_string(name)
                || builtin_wrapper_string_cast_is_owning(name, sig));
        if let Some(label) = emit_internal_arity_invoker(ctx, name, sig, owns_string_return) {
            return label;
        }
        return emit_runtime_callable_invoker_with_string_owner(
            ctx,
            sig,
            &[],
            owns_string_return,
            false,
        );
    };
    if operation == elephc_builtin_contract::RuntimeBuiltinId::MbConvertVariables {
        let label = ctx.next_global_label("callable_invoker");
        let defaults = crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(
            ctx.module, None, sig,
        );
        let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
            internal_arity: None,
            label: &label,
            sig,
            captures: &[],
            mbstring_operation: None,
            mbstring_variable_ref_warnings: true,
            owns_string_return: false,
            php_return_status: false,
            defaults: &defaults,
            scalar_guards: None,
        };
        // Out of line, not spliced into the function that first needed it: see
        // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused.
        let scope = ctx.emitter.begin_out_of_line();
        super::super::runtime_callable_invoker::emit_runtime_callable_invoker(
            ctx.emitter, ctx.data, &invoker,
        );
        ctx.emitter.end_out_of_line(scope);
        return label;
    }
    let label = ctx.next_global_label("callable_invoker");
    let defaults = crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(
        ctx.module, None, sig,
    );
    let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
        internal_arity: None,
        label: &label,
        sig,
        captures: &[],
        mbstring_operation: Some(operation),
        mbstring_variable_ref_warnings: false,
        owns_string_return: sig.return_type.codegen_repr() == PhpType::Str,
        php_return_status: false,
        defaults: &defaults,
        scalar_guards: None,
    };
    // Out of line, not spliced into the function that first needed it: see
    // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused.
    let scope = ctx.emitter.begin_out_of_line();
    super::super::runtime_callable_invoker::emit_runtime_callable_invoker(
        ctx.emitter, ctx.data, &invoker,
    );
    ctx.emitter.end_out_of_line(scope);
    label
}

/// Emits the invoker of an internal function that refuses a wrong argument count like php.
///
/// A user function ignores surplus arguments and words a missing one its own way, but php
/// raises `ArgumentCountError: strlen() expects exactly 1 argument, 2 given` for an internal one.
/// The body is keyed by the function's name, since its message names it. Returns `None` when the
/// program carries no arity helper or the signature has named-only shapes the check cannot cover.
fn emit_internal_arity_invoker(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    owns_string_return: bool,
) -> Option<String> {
    let helper = crate::invalid_callback_prelude::ARITY_ERROR_HELPER_NAME;
    if !ctx.module.has_function_named(helper) {
        return None;
    }
    let helper_collector = ctx.callable_function_by_name(helper)?.params.last().is_some_and(|param| {
        param.name == crate::func_args::HIDDEN_ARGS_PARAM
    });
    let regular = sig.params.len();
    let min = (0..regular)
        .filter(|index| sig.defaults.get(*index).and_then(Option::as_ref).is_none())
        .map(|index| index + 1)
        .max()
        .unwrap_or(0);
    let max = sig.variadic.is_none().then_some(regular);
    if crate::codegen::runtime_callable_invoker::needs_callable_argument_normalizer(sig) {
        ctx.shared.require_callable_argument_normalizer();
    }
    let defaults = crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(ctx.module, None, sig);
    // The name rides in a marker "capture" so the per-worker cache tells two builtins of the same
    // signature apart; the invoker itself captures nothing.
    let marker = [(format!("internal:{name}"), PhpType::Void, false)];
    if let Some(label) = ctx.shared.runtime_callable_invoker(sig, &marker, owns_string_return, false, &defaults, 0, None) {
        return Some(label);
    }
    let key = format!("callable_invoker:internal:{name}:{:?}:{owns_string_return}:{:?}", sig, defaults);
    let label = ctx.keyed_global_label(&key, "callable_invoker");
    let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
        internal_arity: Some(super::super::runtime_callable_invoker::InternalArity {
            name,
            min,
            max,
            helper_collector,
        }),
        label: &label,
        sig,
        captures: &[],
        mbstring_operation: None,
        mbstring_variable_ref_warnings: false,
        owns_string_return,
        php_return_status: false,
        defaults: &defaults,
        scalar_guards: None,
    };
    let scope = ctx.emitter.begin_out_of_line();
    let _ = ctx.emit_keyed_helper_once(&key, |ctx| {
        super::super::runtime_callable_invoker::emit_runtime_callable_invoker(
            ctx.emitter,
            ctx.data,
            &invoker,
        );
    });
    ctx.emitter.end_out_of_line(scope);
    ctx.shared.cache_runtime_callable_invoker(sig, &marker, owns_string_return, false, &defaults, 0, None, &label);
    Some(label)
}

/// Emits an invoker whose result-copy policy follows the concrete callee's string ownership.
pub(super) fn emit_runtime_callable_invoker_with_string_owner(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    owns_string_return: bool,
    php_return_status: bool,
) -> String {
    emit_runtime_callable_invoker_in_class(ctx, sig, captures, owns_string_return, php_return_status, None)
}

/// Emits a descriptor invoker whose defaults resolve in the DECLARING class's constant scope.
///
/// `self::`, `static::` and `parent::` in a parameter default answer to the class that declares
/// the callee, so a method invoker must name it. A free function passes `None`.
pub(super) fn emit_runtime_callable_invoker_in_class(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    owns_string_return: bool,
    php_return_status: bool,
    current_class: Option<&str>,
) -> String {
    emit_runtime_callable_invoker_inline_impl(
        ctx,
        sig,
        captures,
        owns_string_return,
        php_return_status,
        current_class,
        None,
        false,
    )
}

/// Emits a bounded invoker whose string-result policy follows the concrete callee, with
/// defaults resolved in the DECLARING class's constant scope (`None` for a free function).
pub(super) fn emit_runtime_callable_invoker_bounded_in_class(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    owns_string_return: bool,
    php_return_status: bool,
    current_class: Option<&str>,
) -> String {
    emit_runtime_callable_invoker_inline_impl(
        ctx,
        sig,
        captures,
        owns_string_return,
        php_return_status,
        current_class,
        None,
        true,
    )
}

/// Shared body of the inline invoker emitters; `guard_callee` overrides the descriptor name in
/// scalar-parameter errors.
///
/// An invoker shared through the cache takes its name from the cache key, so every worker that
/// reaches it spells the same symbol. The bounded form is never shared: it keeps a host-scoped
/// name, because nothing else may reference it, and it is not marked as a keyed helper, or the
/// merge would treat two different invokers as copies of one and drop a referenced definition.
fn emit_runtime_callable_invoker_inline_impl(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    owns_string_return: bool,
    php_return_status: bool,
    current_class: Option<&str>,
    guard_callee: Option<&str>,
    catch_native_throws: bool,
) -> String {
    // The invoker only needs to know whether the callee has a declaration line: the line itself
    // is read from the descriptor's signature record at run time. Keying on the real line would
    // give two callables of one signature two invokers.
    let line_free_sig;
    let sig = if sig.decl_line > 1 {
        line_free_sig = FunctionSig { decl_line: 1, ..sig.clone() };
        &line_free_sig
    } else {
        sig
    };
    if crate::codegen::runtime_callable_invoker::needs_callable_argument_normalizer(sig) {
        ctx.shared.require_callable_argument_normalizer();
    }
    let defaults = crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(
        ctx.module,
        current_class,
        sig,
    );
    // A user callable (the descriptors that report a PHP return status) checks boxed arguments
    // bound to its declared scalar parameters like a direct call does. The methods of the
    // internal `ext/uri` prelude classes are exempt, as their direct calls are: PHP coerces a
    // `null` there with a deprecation. Whether the invoker checks keys its cache entry.
    let internal_callee = current_class.is_some_and(crate::uri_prelude::is_internal_uri_class);
    let scalar_guards = invoker_scalar_guards(ctx, sig, php_return_status, guard_callee, internal_callee);
    // 0: no checks, 1: checks, 2: strict-mode checks only (an internal URI method).
    let scalar_guarded = scalar_guards.as_ref().map_or(0, |guards| if guards.strict_only { 2 } else { 1 });
    let guard_callee = scalar_guards.as_ref().and_then(|guards| guards.callee.clone());
    if !catch_native_throws {
        if let Some(label) = ctx.shared.runtime_callable_invoker(
            sig,
            captures,
            owns_string_return,
            php_return_status,
            &defaults,
            scalar_guarded,
            guard_callee.as_deref(),
        ) {
            return label;
        }
    }
    // The eval-boundary form is keyed too: a per-body label gave every function that needs one
    // its own thunk table, so which workers emitted what (and how many reflection thunks a
    // program carried) depended on how bodies were partitioned.
    let key = format!(
        "callable_invoker:{}:{:?}:{:?}:{}:{}:{:?}:{}:{:?}",
        if catch_native_throws { "boundary" } else { "plain" },
        sig, captures, owns_string_return, php_return_status, defaults, scalar_guarded, guard_callee
    );
    let label = ctx.keyed_global_label(&key, "callable_invoker");
    let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
        internal_arity: None,
        label: &label,
        sig,
        captures,
        mbstring_operation: None,
        mbstring_variable_ref_warnings: false,
        owns_string_return,
        php_return_status,
        defaults: &defaults,
        scalar_guards,
    };
    // Out of line, not spliced into the function that first needed it: see
    // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused. The shared
    // form is also a keyed helper, so the parallel merge keeps one copy across workers.
    let scope = ctx.emitter.begin_out_of_line();
    if catch_native_throws {
        if ctx.shared.first_keyed_helper_emission(&key) {
            ctx.emit_keyed_helper(&key, |ctx| {
                super::super::runtime_callable_invoker::emit_runtime_callable_invoker_with_exception_boundary(
                    ctx.emitter,
                    ctx.data,
                    &invoker,
                );
            });
        }
    } else {
        let _ = ctx.emit_keyed_helper_once(&key, |ctx| {
            super::super::runtime_callable_invoker::emit_runtime_callable_invoker(
                ctx.emitter,
                ctx.data,
                &invoker,
            );
        });
    }
    ctx.emitter.end_out_of_line(scope);
    if !catch_native_throws {
        ctx.shared.cache_runtime_callable_invoker(
            sig,
            captures,
            owns_string_return,
            php_return_status,
            &defaults,
            scalar_guarded,
            guard_callee.as_deref(),
            &label,
        );
    }
    label
}


/// Reports whether a declared scalar parameter needs the shared invoker numeric helpers.
///
/// Exact `int`/`float` parameters use them, and so do nullable numeric unions (`?int`, `?float`),
/// which the invoker's scalar guard converts through the same helpers before boxing or tagging
/// the result.
fn scalar_guard_needs_numeric_helpers(ty: &PhpType) -> bool {
    match ty {
        PhpType::Int | PhpType::Float => true,
        PhpType::Union(members) => members
            .iter()
            .any(|member| matches!(member, PhpType::Int | PhpType::Float)),
        _ => false,
    }
}

/// Returns the scalar-parameter checks a user callable's invoker performs, emitting the shared
/// numeric helpers the first time an `int`/`float` parameter needs them.
///
/// Builtin and extern descriptors (`php_return_status == false`) never check: PHP only
/// deprecates `null` for builtins, and externs bind through the C ABI.
fn invoker_scalar_guards(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    php_return_status: bool,
    callee: Option<&str>,
    strict_only: bool,
) -> Option<crate::codegen::runtime_callable_invoker::InvokerScalarGuards> {
    if !php_return_status {
        return None;
    }
    let guarded = (0..sig.params.len())
        .filter_map(|index| crate::types::param_binding::runtime_scalar_guard_param(sig, index))
        .collect::<Vec<_>>();
    if guarded.is_empty() {
        return None;
    }
    if !strict_only && guarded.iter().any(|ty| scalar_guard_needs_numeric_helpers(ty)) {
        super::scalar_param_guard::emit_invoker_numeric_param_helpers(ctx);
    }
    Some(crate::codegen::runtime_callable_invoker::InvokerScalarGuards {
        stringable: super::objects::classify_named_target(ctx, "Stringable"),
        eval_bridge: ctx.module.required_runtime_features.eval_bridge
            && !ctx.module.no_interpreter,
        callee: callee.map(str::to_string),
        strict_only,
    })
}

/// Whether a builtin's callable wrapper can only run through the interpreter.
///
/// A closed-world module links no eval scope, so a wrapper for one of these builtins would
/// reference an ABI the build does not provide: `extract()` writes into an eval activation
/// scope, the highlighters own the interpreter's tokenizer, the autoload queue lives there, and
/// the runtime opcache tier is interpreter state.
pub(in crate::codegen) fn builtin_callable_wrapper_needs_interpreter(
    module: &crate::ir::Module,
    name: &str,
) -> bool {
    if !module.no_interpreter {
        return false;
    }
    let key = crate::names::php_symbol_key(name.trim_start_matches('\\'));
    let Some(def) = crate::builtins::registry::lookup(&key) else {
        return false;
    };
    const INTERPRETER_ONLY: [crate::ir::RuntimeFnId; 6] = [
        crate::ir::RuntimeFnId::Extract,
        crate::ir::RuntimeFnId::HighlightFile,
        crate::ir::RuntimeFnId::HighlightString,
        crate::ir::RuntimeFnId::SplAutoloadRegister,
        crate::ir::RuntimeFnId::SplAutoloadUnregister,
        crate::ir::RuntimeFnId::ElephcOpcacheRtCompile,
    ];
    let functions = def.spec.semantics.runtime_functions;
    INTERPRETER_ONLY
        .iter()
        .any(|runtime_fn| functions.contains(*runtime_fn))
}

/// Emits a synthetic EIR builtin wrapper so callable descriptors can use the PHP ABI.
///
/// The wrapper raises the builtin's contract deprecation, since every dynamic call form
/// (first-class callable, string or array callable, callback) enters it.
pub(in crate::codegen) fn emit_runtime_builtin_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    strict_php: bool,
) -> Result<String> {
    emit_runtime_call_wrapper_inline(
        ctx,
        name,
        sig,
        RuntimeCallWrapperKind::Builtin {
            strict_php,
            reports_deprecation: reports_wrapper_deprecation(name),
        },
    )
}

/// Emits the builtin wrapper the eval runtime bridge registers as an internal function.
///
/// Magician raises the contract deprecation itself before it binds the arguments, under its
/// own `@` silencing, so this wrapper does not raise it again. Builtins without an active
/// deprecation share the ordinary wrapper.
pub(in crate::codegen) fn emit_eval_bridge_builtin_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    strict_php: bool,
) -> Result<String> {
    emit_runtime_call_wrapper_inline(
        ctx,
        name,
        sig,
        RuntimeCallWrapperKind::Builtin { strict_php, reports_deprecation: false },
    )
}

/// Returns whether a builtin's callable wrapper raises a deprecation under the selected
/// PHP profile.
fn reports_wrapper_deprecation(name: &str) -> bool {
    crate::builtins::registry::lookup(name).is_some_and(|def| {
        crate::builtins::registry::active_deprecation_message(
            def,
            crate::codegen::compile_php_version(),
        )
        .is_some()
    })
}

/// Returns the registry/runtime-descriptor ABI used by builtin callable wrappers.
pub(in crate::codegen) fn runtime_builtin_wrapper_sig(name: &str, sig: &FunctionSig) -> FunctionSig {
    let mut sig = sig.clone();
    // `array_rand` forwards to a prelude helper whose first parameter is `mixed`: the helper
    // validates the array and raises PHP's TypeError, so the wrapper must hand it a boxed
    // value instead of assuming the descriptor already bound an array.
    if crate::names::php_symbol_key(name.trim_start_matches('\\')) == "array_rand" {
        if let Some((_, ty)) = sig.params.first_mut() {
            *ty = PhpType::Mixed;
        }
        if let Some(ty) = sig.param_type_exprs.first_mut() {
            *ty = None;
        }
    }
    // `proc_terminate()`/`proc_nice()` hand their raw operands to a prelude helper that
    // applies php-src's checks: an `int` slot here would let the invoker cast `[9]` to `1`.
    if crate::builtins::proc::callable_takes_boxed_operands(name) {
        for (index, (_, ty)) in sig.params.iter_mut().enumerate() {
            if !sig.ref_params.get(index).copied().unwrap_or(false) {
                *ty = PhpType::Mixed;
                if let Some(type_expr) = sig.param_type_exprs.get_mut(index) {
                    *type_expr = None;
                }
            }
        }
    }
    if let Some(def) = crate::builtins::registry::lookup(name) {
        if let crate::builtins::semantics::BuiltinRuntimeFunctions::One(runtime_fn) =
            def.spec.semantics.runtime_functions
        {
            runtime_fn.refine_runtime_callable_wrapper_sig(&mut sig);
        }
    }
    sig
}

/// Emits an EIR extern wrapper inline so descriptors can point at PHP-ABI code.
pub(in crate::codegen) fn emit_runtime_extern_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
) -> Result<String> {
    emit_runtime_call_wrapper_inline(ctx, name, sig, RuntimeCallWrapperKind::Extern)
}

/// Kind of call instruction used by a descriptor entry wrapper.
#[derive(Clone, Copy)]
enum RuntimeCallWrapperKind {
    /// A registry builtin. `reports_deprecation` is set only for a builtin whose contract
    /// deprecation is active, so the eval bridge's silent variant of every other builtin is
    /// the same cached wrapper.
    Builtin { strict_php: bool, reports_deprecation: bool },
    Extern,
}

/// Emits a synthetic EIR wrapper that forwards PHP-ABI descriptor entry calls.
fn emit_runtime_call_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<String> {
    if matches!(kind, RuntimeCallWrapperKind::Builtin { .. })
        && builtin_callable_wrapper_needs_interpreter(ctx.module, name)
    {
        return emit_unavailable_builtin_wrapper(ctx, name, sig, kind);
    }
    let cached = match kind {
        RuntimeCallWrapperKind::Builtin { strict_php, reports_deprecation } => {
            ctx.shared.runtime_builtin_wrapper(name, sig, strict_php, reports_deprecation)
        }
        RuntimeCallWrapperKind::Extern => ctx.shared.runtime_extern_wrapper(name, sig),
    };
    if let Some(label) = cached {
        return Ok(label);
    }
    let label_prefix = match kind {
        RuntimeCallWrapperKind::Builtin { .. } => "callable_builtin",
        RuntimeCallWrapperKind::Extern => "callable_extern",
    };
    let strictness = match kind {
        RuntimeCallWrapperKind::Builtin { strict_php, .. } => strict_php,
        RuntimeCallWrapperKind::Extern => false,
    };
    // Keyed, so every codegen worker that reaches this wrapper spells the same symbol.
    let key = format!("{}:{}:{:?}:{}", label_prefix, name, sig, strictness);
    let label = ctx.keyed_global_label(&key, label_prefix);
    // Reserve the label before lowering the synthetic body. A callable-taking builtin
    // can itself require the open runtime callable table while its wrapper is being
    // emitted. Publishing the reservation here makes that recursion reuse this entry
    // instead of recursively cloning and lowering the same wrapper forever.
    match kind {
        RuntimeCallWrapperKind::Builtin { strict_php, reports_deprecation } => {
            ctx.shared.cache_runtime_builtin_wrapper(
                name,
                sig,
                strict_php,
                reports_deprecation,
                &label,
            )
        }
        RuntimeCallWrapperKind::Extern => {
            ctx.shared.cache_runtime_extern_wrapper(name, sig, &label)
        }
    }
    emit_runtime_call_wrapper_body(ctx, &key, &label, name, sig, kind)?;
    // Wrappers reached while another held the module copy waited for it: nothing is copied for them.
    while !ctx.shared.wrapper_module_held() {
        let Some(pending) = ctx.shared.pop_pending_wrapper() else { break };
        emit_runtime_call_wrapper_body(ctx, &pending.key, &pending.label, &pending.name, &pending.sig, pending.kind)?;
    }
    Ok(label)
}

/// Emits the stub a closed-world build points an interpreter-only builtin's callable name at.
///
/// The case table still offers the name (PHP makes it callable); actually invoking it cannot
/// work without the interpreter, so the stub reports the missing function and exits instead of
/// referencing the eval scope ABI the runtime object does not build. The body is emitted once
/// per wrapper key and never spliced into the caller.
fn emit_unavailable_builtin_wrapper(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<String> {
    let key = format!("callable_unavailable:{}:{:?}", name, sig);
    let label = ctx.keyed_global_label(&key, "callable_unavailable");
    if let RuntimeCallWrapperKind::Builtin { strict_php, reports_deprecation } = kind {
        ctx.shared.cache_runtime_builtin_wrapper(
            name,
            sig,
            strict_php,
            reports_deprecation,
            &label,
        );
    }
    let scope = ctx.emitter.begin_out_of_line();
    let _ = ctx.emit_keyed_helper_once(&key, |ctx| {
        let (message, len) = ctx.data.add_string(
            format!("Call to undefined function {name}() in a build without the interpreter")
                .as_bytes(),
        );
        ctx.emitter.label_global(&label);
        crate::codegen::abi::emit_fatal_write(ctx.emitter, &message, len);
        crate::codegen::abi::emit_exit(ctx.emitter, 1);
    });
    ctx.emitter.end_out_of_line(scope);
    Ok(label)
}

/// A wrapper whose body waits for the module copy another wrapper holds.
pub(in crate::codegen) struct PendingWrapper {
    key: String,
    label: String,
    name: String,
    sig: FunctionSig,
    kind: RuntimeCallWrapperKind,
}

#[cfg(test)]
impl PendingWrapper {
    /// A queue entry that only names its label, for the queue's own tests.
    pub(in crate::codegen) fn named(label: &str) -> Self {
        Self {
            key: label.to_string(), label: label.to_string(), name: label.to_string(),
            sig: FunctionSig { decl_line: 0,
                params: Vec::new(), param_type_exprs: Vec::new(), param_attributes: Vec::new(),
                defaults: Vec::new(), return_type: PhpType::Void, declared_return: false,
                by_ref_return: false, ref_params: Vec::new(), declared_params: Vec::new(),
                variadic: None, deprecation: None, is_generator: false,
            },
            kind: RuntimeCallWrapperKind::Extern,
        }
    }

    /// The label of the wrapper this entry waits to emit.
    pub(in crate::codegen) fn label(&self) -> &str { &self.label }
}

/// Lowers and emits the body of a wrapper whose label is reserved, or queues it behind the wrapper
/// that holds the module copy.
fn emit_runtime_call_wrapper_body(
    ctx: &mut FunctionContext<'_>,
    key: &str,
    label: &str,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<()> {
    // The wrapper is lowered against the module itself whenever every data entry its body names
    // is already interned -- the common case: an extern's own name, a builtin's messages. Only a
    // body that must intern something new, or one of the two builtins whose body is a full
    // semantic lowering, gets a private copy. Copying the WHOLE module (every body, every class)
    // for each of the hundreds of wrappers a callable-string table reaches was over half of the
    // codegen phase, serially, on Laravel and Symfony.
    let module = ctx.module;
    let mut copied_module = None;
    let read_only = if wrapper_needs_full_lowering(name, sig, kind) {
        None
    } else {
        let mut missed = false;
        let wrapper = build_runtime_call_wrapper_function(
            WrapperData::ReadOnly { module, missed: &mut missed },
            &label,
            name,
            sig,
            kind,
        )?;
        (!missed).then_some(wrapper)
    };
    let wrapper = match read_only {
        Some(wrapper) => wrapper,
        None => {
            // One copy serves every wrapper in turn; a wrapper reached while another holds it waits
            // (copying the whole module per nested wrapper was 45 GB on the Symfony Demo).
            let Some(mut owned) = ctx.shared.take_wrapper_module(module) else {
                ctx.shared.defer_wrapper(PendingWrapper {
                    key: key.to_string(), label: label.to_string(), name: name.to_string(),
                    sig: sig.clone(), kind,
                });
                return Ok(());
            };
            let wrapper = build_runtime_call_wrapper_function(
                WrapperData::Owned(&mut owned),
                &label,
                name,
                sig,
                kind,
            );
            // A failed build hands the copy back too: a copy that stays held would queue every
            // later wrapper behind a holder that never returns.
            let wrapper = match wrapper {
                Ok(wrapper) => wrapper,
                Err(error) => {
                    ctx.shared.return_wrapper_module(owned);
                    return Err(error);
                }
            };
            copied_module = Some(owned);
            wrapper
        }
    };
    let wrapper_module: &crate::ir::Module = copied_module.as_deref().unwrap_or(module);
    ctx.shared.record_generated_runtime_features(&wrapper);
    // Out of line, not spliced into the function that first needed it: see
    // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused. Keyed, so
    // the parallel merge keeps one copy of the wrapper across workers.
    let scope = ctx.emitter.begin_out_of_line();
    let emitted = ctx.emit_keyed_helper_once(&key, |ctx| {
        super::super::block_emit::emit_synthetic_function_with_label(
            wrapper_module,
            &wrapper,
            &label,
            ctx.emitter,
            ctx.data,
            ctx.shared,
            false,
        )
    })
    .unwrap_or(Ok(()));
    // Closed on the error path too: the scope holds the caller's text, and returning early with
    // it would drop everything the caller had emitted so far.
    ctx.emitter.end_out_of_line(scope);
    // The copy goes back before an emission error propagates, for the same reason.
    if let Some(copy) = copied_module {
        ctx.shared.return_wrapper_module(copy);
    }
    emitted?;
    Ok(())
}

/// Where a wrapper body's data entries come from.
///
/// `ReadOnly` looks every entry up in the module as it stands and flags a miss instead of
/// interning; `Owned` interns into a private copy of the module.
enum WrapperData<'a> {
    ReadOnly { module: &'a crate::ir::Module, missed: &'a mut bool },
    Owned(&'a mut crate::ir::Module),
}

impl WrapperData<'_> {
    /// Returns the lowered functions of the module the wrapper is built against, for the callee
    /// signature a generated wrapper call must match.
    fn functions(&self) -> &[crate::ir::Function] {
        match self {
            Self::Owned(module) => &module.functions,
            Self::ReadOnly { module, .. } => &module.functions,
        }
    }

    /// Returns the id of a string literal, interning it only into an owned copy.
    fn string(&mut self, value: &str) -> crate::ir::DataId {
        match self {
            Self::Owned(module) => module.data.intern_string(value),
            Self::ReadOnly { module, missed } => module.data.string_id(value).unwrap_or_else(|| {
                **missed = true;
                crate::ir::DataId::from_raw(0)
            }),
        }
    }

    /// Returns the literal text of an already-interned string data id.
    fn string_literal(&self, id: crate::ir::DataId) -> Option<String> {
        match self {
            Self::Owned(module) => module.data.strings.get(id.as_raw() as usize).cloned(),
            Self::ReadOnly { module, .. } => module.data.strings.get(id.as_raw() as usize).cloned(),
        }
    }

    /// Returns the id of a function name, interning it only into an owned copy.
    fn function_name(&mut self, value: &str) -> crate::ir::DataId {
        match self {
            Self::Owned(module) => module.data.intern_function_name(value),
            Self::ReadOnly { module, missed } => {
                module.data.function_name_id(value).unwrap_or_else(|| {
                    **missed = true;
                    crate::ir::DataId::from_raw(0)
                })
            }
        }
    }
}

/// Returns whether a builtin wrapper's body is a full semantic lowering, which interns freely.
fn wrapper_needs_full_lowering(name: &str, sig: &FunctionSig, kind: RuntimeCallWrapperKind) -> bool {
    let RuntimeCallWrapperKind::Builtin { .. } = kind else {
        return false;
    };
    let runtime_function = |id| {
        crate::builtins::registry::lookup(name).is_some_and(|def| {
            def.spec.semantics.runtime_functions
                == crate::builtins::semantics::BuiltinRuntimeFunctions::One(id)
        })
    };
    wrapper_lowers_as_checked_call(name, sig)
        || wrapper_lowers_as_direct_helper_call(name, sig)
        || crate::builtins::registry::lookup(name).is_some_and(|def| matches!(
        def.spec.semantics.argument_lowering,
        crate::builtins::semantics::BuiltinArgumentLowering::WeakStringUnion { .. }
    )) || (runtime_function(crate::ir::RuntimeFnId::ArrayMerge) && sig.variadic.is_some())
        || (runtime_function(crate::ir::RuntimeFnId::Usort)
            && sig.params.first().is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed))
}

/// Whether a builtin wrapper passes as many operands as a direct call that a prelude helper
/// answers (by-reference outputs the raw runtime call cannot fill).
fn wrapper_lowers_as_direct_helper_call(name: &str, sig: &FunctionSig) -> bool {
    sig.variadic.is_none() && crate::ir_lower::by_reference_arity_helper(name, sig.params.len()).is_some()
}

/// Whether a builtin wrapper takes a `mixed` (or union) operand, which only the full lowering of
/// a direct call can read: the wrapper is then built from that call (`lower_checked_builtin_callable`).
fn wrapper_lowers_as_checked_call(name: &str, sig: &FunctionSig) -> bool {
    use crate::builtins::semantics::{BuiltinArgumentLowering, BuiltinRuntimeFunctions};
    let Some(def) = crate::builtins::registry::lookup(name) else {
        return false;
    };
    if matches!(def.spec.semantics.argument_lowering, BuiltinArgumentLowering::ArrayInternalPointer(_))
        || def.spec.semantics.runtime_functions
            == BuiltinRuntimeFunctions::One(crate::ir::RuntimeFnId::CloneWith)
    {
        return false;
    }
    let variadic = sig.variadic.as_deref();
    // A `mixed` operand, or a container whose layout the descriptor cannot prove (a declared
    // `array` may be a packed list or a hash at run time).
    sig.params.iter().any(|(param, ty)| {
        (variadic != Some(param.as_str()) || sig.params.len() == 1)
            && matches!(
                ty.codegen_repr(),
                PhpType::Mixed
                    | PhpType::Union(_)
                    | PhpType::Array(_)
                    | PhpType::AssocArray { .. }
                    | PhpType::Iterable
            )
    })
}

/// Builds the EIR body for a PHP-ABI wrapper around a builtin or extern call.
fn build_runtime_call_wrapper_function(
    mut data: WrapperData<'_>,
    label: &str,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<Function> {
    if let (
        RuntimeCallWrapperKind::Builtin { strict_php, .. },
        WrapperData::Owned(module),
    ) = (kind, &mut data)
    {
        let module: &mut crate::ir::Module = module;
        // GMP's homes lower through the prelude helper graph, which first-class callable
        // wrappers must reproduce. Other EIR-graph homes already build their own callable
        // body through the generic wrapper path, so widening this predicate would duplicate
        // their allocation graph (for example `gc_status`).
        let prepared_eir_lowering = crate::builtins::registry::lookup(name).is_some_and(|def| {
            def.spec.semantics.runtime_functions
                == crate::builtins::semantics::BuiltinRuntimeFunctions::None
                && matches!(
                    def.spec.semantics.lowering,
                    crate::builtins::semantics::BuiltinLowering::Eir(_)
                )
                && elephc_builtin_contract::lookup(name)
                    .is_some_and(|contract| contract.module == elephc_builtin_contract::PhpModule::Gmp)
        });
        // The boxed proc wrappers reuse it too, so the helper sees the caller's strict_types,
        // and so does every runtime target whose wrapper binds by the caller's mode.
        if prepared_eir_lowering
            || crate::builtins::proc::callable_takes_boxed_operands(name)
            || crate::builtins::registry::lookup(name).is_some_and(|def| matches!(
            def.spec.semantics.argument_lowering,
            crate::builtins::semantics::BuiltinArgumentLowering::WeakStringUnion { .. }
        ) || matches!(
            def.spec.semantics.runtime_functions,
            crate::builtins::semantics::BuiltinRuntimeFunctions::One(target)
                if target.callable_wrapper_reads_caller_strict_types()
        )) {
            let function = crate::ir_lower::lower_prepared_builtin_callable(
                module, label, name, sig, strict_php,
            );
            crate::ir::validate_function(&function).map_err(|error|
                CodegenIrError::invalid_module(format!("prepared builtin callable: {error:?}")))?;
            return Ok(function);
        }
        let packed_merge = crate::builtins::registry::lookup(name).is_some_and(|def| {
            def.spec.semantics.runtime_functions
                == crate::builtins::semantics::BuiltinRuntimeFunctions::One(crate::ir::RuntimeFnId::ArrayMerge)
        }) && sig.variadic.is_some();
        if packed_merge {
            // Keep the public variadic signature, but validate and unpack it before
            // crossing the two-operand backend boundary. Full body lowering owns the pack.
            let function = crate::ir_lower::lower_array_merge_callable(module, label, sig, strict_php);
            crate::ir::validate_function(&function).map_err(|error| {
                CodegenIrError::invalid_module(format!("array merge callable wrapper: {error:?}"))
            })?;
            return Ok(function);
        }
        let boxed_user_sort = crate::builtins::registry::lookup(name).is_some_and(|def| {
            def.spec.semantics.runtime_functions
                == crate::builtins::semantics::BuiltinRuntimeFunctions::One(crate::ir::RuntimeFnId::Usort)
        }) && sig.params.first().is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Mixed);
        if boxed_user_sort {
            // The graph owns reference capture and normal/exceptional publication. A raw
            // RuntimeCall would bypass that graph and treat a Mixed cell as an array header.
            let function = crate::ir_lower::lower_boxed_usort_callable(module, label, sig, strict_php);
            crate::ir::validate_function(&function).map_err(|error| {
                CodegenIrError::invalid_module(format!("boxed sort callable wrapper: {error:?}"))
            })?;
            return Ok(function);
        }
        // A builtin whose direct call of this arity is a prelude helper filling by-reference
        // outputs (`exec($c, $out, $code)`) is that direct call, not a raw runtime call.
        if wrapper_lowers_as_direct_helper_call(name, sig) {
            let function = crate::ir_lower::lower_direct_call_callable(module, label, name, sig, strict_php);
            crate::ir::validate_function(&function).map_err(|error| {
                CodegenIrError::invalid_module(format!("direct-call builtin callable wrapper: {error:?}"))
            })?;
            return Ok(function);
        }
        // Operands known only at run time take the route a direct call with `mixed` operands
        // takes (the compat preludes, the gradual array helpers); the raw runtime lowering reads
        // one static layout and either refuses the rest or answers a wrong value. A call that
        // does not check keeps the raw wrapper below.
        if wrapper_lowers_as_checked_call(name, sig) {
            if let Some(function) =
                crate::ir_lower::lower_checked_builtin_callable(module, label, name, sig, strict_php)
            {
                crate::ir::validate_function(&function).map_err(|error| {
                    CodegenIrError::invalid_module(format!("checked builtin callable wrapper: {error:?}"))
                })?;
                return Ok(function);
            }
        }
    }
    let carries_invocation_scope = matches!(
        kind,
        RuntimeCallWrapperKind::Builtin { .. }
    ) && crate::builtins::registry::lookup(name).is_some_and(|def| {
        def.spec.semantics.runtime_functions
            == crate::builtins::semantics::BuiltinRuntimeFunctions::One(
                crate::ir::RuntimeFnId::CloneWith,
            )
    });
    let return_php_type = wrapper_return_php_type(&sig.return_type);
    let mut function = Function::new(
        label.to_string(),
        wrapper_return_ir_type(&return_php_type),
        return_php_type.clone(),
    );
    function.signature = Some(sig.clone());
    // Lets typed runtime lowering know its string result feeds a descriptor invoker owner.
    function.flags.is_callback_wrapper = matches!(kind, RuntimeCallWrapperKind::Builtin { .. });
    let mut params = wrapper_function_params(sig);
    if carries_invocation_scope {
        params.push(FunctionParam {
            name: "__elephc_invocation_scope".to_string(),
            ir_type: IrType::I64,
            php_type: PhpType::Int,
            by_ref: false,
            variadic: false,
        });
    }
    function.params = params.clone();
    for param in params {
        function.add_local(
            Some(param.name.clone()),
            param.ir_type,
            param.php_type.clone(),
            LocalKind::PhpLocal,
        );
    }

    let extern_name = matches!(kind, RuntimeCallWrapperKind::Extern).then(|| data.function_name(name));
    let mut builder = Builder::new(&mut function);
    let entry = builder.create_named_block("entry", Vec::new());
    builder.set_entry(entry);
    builder.position_at_end(entry);
    let mut operands = wrapper_param_operands(&mut builder, sig);
    if carries_invocation_scope {
        let profile = builder.emit_load_local(
            LocalSlotId::from_raw(sig.params.len() as u32),
            IrType::I64,
            PhpType::Int,
        );
        operands.push(decode_invocation_scope(&mut builder, profile));
    }
    let pointer_op = match kind {
        RuntimeCallWrapperKind::Builtin { .. } => crate::builtins::registry::lookup(name).and_then(
            |def| match def.spec.semantics.argument_lowering {
                crate::builtins::semantics::BuiltinArgumentLowering::ArrayInternalPointer(op) => {
                    Some(op)
                }
                _ => None,
            },
        ),
        RuntimeCallWrapperKind::Extern => None,
    };
    let result = if let Some(op) = pointer_op {
        // A descriptor call hands the pointer builtins a fresh array value, so there is no
        // cursor slot to read: start at the first position, exactly as the direct-call lowering
        // does for a non-local receiver (`lower_array_internal_pointer`).
        let container = operands[0];
        let cursor = builder.emit_const_i64(0);
        let cursor = match op.seek_mode() {
            None => cursor,
            Some(mode) => {
                let mode = builder.emit_const_i64(mode);
                builder
                    .emit_with_effects(
                        Op::RuntimeCall,
                        vec![container, cursor, mode],
                        Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(
                            crate::ir::RuntimeFnId::ArrayPtrSeek,
                        ))),
                        IrType::I64,
                        PhpType::Int,
                        Ownership::NonHeap,
                        crate::ir::RuntimeFnId::ArrayPtrSeek.effects(),
                        None,
                    )
                    .expect("array_ptr_seek produces a value")
            }
        };
        let target = if op.reads_key() {
            crate::ir::RuntimeFnId::ArrayPtrKey
        } else {
            crate::ir::RuntimeFnId::ArrayPtrValue
        };
        let value = builder
            .emit_with_effects(
                Op::RuntimeCall,
                vec![container, cursor],
                Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::Function(target))),
                wrapper_return_ir_type(&return_php_type),
                return_php_type.clone(),
                Ownership::Owned,
                target.effects(),
                None,
            )
            .expect("array pointer read produces a value");
        Some(value)
    } else {
    match kind {
        RuntimeCallWrapperKind::Builtin { strict_php, reports_deprecation } => {
            let def = crate::builtins::registry::lookup(name).ok_or_else(|| {
                CodegenIrError::invalid_module(format!(
                    "callable wrapper {} is not registry-backed",
                    name,
                ))
            })?;
            let uncast = operands.clone();
            let operands = coerce_gradual_wrapper_operands(&mut builder, name, sig, operands);
            // `mb_convert_variables` returns a fresh native string and never aliases an operand,
            // so the persisted copy that casting its boxed `$to_encoding` made is the wrapper's
            // to release: one heap string leaked per call through `call_user_func_array()`.
            let owned_string_casts: Vec<ValueId> = if name.eq_ignore_ascii_case("mb_convert_variables") {
                let declared = crate::types::first_class_callable_builtin_sig(name);
                operands.iter().zip(&uncast).enumerate().filter(|(index, (cast, original))| {
                    cast != original && declared.as_ref().is_some_and(|declared| {
                        declared.params.get(*index).is_some_and(|(_, ty)| ty.codegen_repr() == PhpType::Str)
                    })
                }).map(|(_, (cast, _))| *cast).collect()
            } else {
                Vec::new()
            };
            let deprecation = reports_deprecation
                .then(|| {
                    crate::builtins::registry::active_deprecation_message(
                        def,
                        crate::codegen::compile_php_version(),
                    )
                })
                .flatten();
            if let Some(message) = deprecation {
                emit_wrapper_builtin_deprecation(&mut builder, &mut data, &message);
            }
            let mut lowering = WrapperBuiltinLoweringContext {
                builder: &mut builder,
                data: &mut data,
                strict_php,
            };
            let result = crate::builtins::semantics::lower_registry_call(
                &mut lowering,
                def,
                &operands,
                &return_php_type,
                crate::span::Span::dummy(),
            )
            .map_err(|error| {
                CodegenIrError::invalid_module(format!(
                    "callable wrapper lowering for {} failed: {}",
                    name, error,
                ))
            })?
            .value;
            for cast in owned_string_casts {
                builder.set_value_ownership(cast, Ownership::Owned);
                builder.emit_with_effects(
                    Op::Release,
                    vec![cast],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                    Op::Release.default_effects(),
                    None,
                );
            }
            if builtin_wrapper_string_cast_is_owning(name, sig) {
                // The gradual cast owns a detached string (heap for a string payload, scratch for
                // a number). Persisting it hands the invoker one heap owner whatever the payload
                // was, and the cast's own copy is released here instead of being abandoned.
                builder.set_value_ownership(result, Ownership::Owned);
                let persisted = builder
                    .emit_with_effects(
                        Op::StrPersist,
                        vec![result],
                        None,
                        IrType::Str,
                        PhpType::Str,
                        Ownership::Owned,
                        Op::StrPersist.default_effects(),
                        None,
                    )
                    .expect("str_persist produces a value");
                builder.emit_with_effects(
                    Op::Release,
                    vec![result],
                    None,
                    IrType::Void,
                    PhpType::Void,
                    Ownership::NonHeap,
                    Op::Release.default_effects(),
                    None,
                );
                Some(persisted)
            } else {
                let ownership = wrapper_result_ownership(
                    def.spec.semantics.result_ownership,
                    &return_php_type,
                    name,
                )?;
                builder.set_value_ownership(result, ownership);
                Some(result)
            }
        }
        RuntimeCallWrapperKind::Extern => {
            let result = builder.emit(
                Op::ExternCall,
                operands,
                Some(Immediate::Data(
                    extern_name.expect("an extern wrapper interns its callee's name"),
                )),
                wrapper_return_ir_type(&return_php_type),
                return_php_type.clone(),
                if Ownership::php_type_needs_lifetime_tracking(&return_php_type) {
                    Ownership::Borrowed
                } else {
                    Ownership::NonHeap
                },
            );
            result
        }
    }
    };
    builder.terminate(Terminator::Return { value: result });
    Ok(function)
}

/// Raises a deprecated builtin's `E_DEPRECATED` at the wrapper's entry, after its arguments
/// were bound and before the builtin runs, reported at the file and line of the dynamic call
/// (`DiagnosticCallerFile` / `DiagnosticCallerLine`). Direct calls raise it while the call
/// is lowered and never enter the wrapper, so each call reports once.
fn emit_wrapper_builtin_deprecation(
    builder: &mut Builder<'_>,
    data: &mut WrapperData<'_>,
    message: &str,
) {
    let message = data.string(message);
    let message = builder.emit_const_str(message);
    let level = builder.emit_const_i64(8_192);
    let core = |builder: &mut Builder<'_>, operation: crate::ir::CoreBuiltinOp, php_type: PhpType| {
        builder
            .emit_with_effects(
                Op::CoreBuiltin,
                Vec::new(),
                Some(Immediate::I64(operation.as_i64())),
                IrType::from_php(&php_type),
                php_type.clone(),
                Ownership::for_php_type(&php_type),
                operation.effects(),
                None,
            )
            .expect("diagnostic location operations produce a value")
    };
    let file = core(builder, crate::ir::CoreBuiltinOp::DiagnosticCallerFile, PhpType::Str);
    let line = core(builder, crate::ir::CoreBuiltinOp::DiagnosticCallerLine, PhpType::Int);
    let operation = crate::ir::CoreBuiltinOp::BuiltinDeprecated;
    builder.emit_with_effects(
        Op::CoreBuiltin,
        vec![message, level, file, line],
        Some(Immediate::I64(operation.as_i64())),
        IrType::from_php(&PhpType::Bool),
        PhpType::Bool,
        Ownership::NonHeap,
        operation.effects(),
        None,
    );
}

/// Removes source strictness before the clone wrapper consumes its lexical class id.
fn decode_invocation_scope(builder: &mut Builder<'_>, profile: ValueId) -> ValueId {
    let global = builder.emit_const_i64(-1);
    let strict = builder.emit(Op::ICmp, vec![profile, global],
        Some(Immediate::CmpPredicate(crate::ir::CmpPredicate::Slt)),
        IrType::I64, PhpType::Bool, Ownership::NonHeap).unwrap();
    let decode = builder.create_named_block("scope.strict", Vec::new());
    let merge = builder.create_named_block("scope.decoded", vec![(IrType::I64, PhpType::Int)]);
    builder.terminate(Terminator::CondBr {
        cond: strict, then_target: decode, then_args: Vec::new(),
        else_target: merge, else_args: vec![profile],
    });
    builder.position_at_end(decode);
    let base = builder.emit_const_i64(-3);
    let decoded = builder.emit(Op::ISub, vec![base, profile], None,
        IrType::I64, PhpType::Int, Ownership::NonHeap).unwrap();
    builder.terminate(Terminator::Br { target: merge, args: vec![decoded] });
    builder.position_at_end(merge);
    builder.block_param(merge, 0)
}

/// Casts a GRADUAL wrapper operand to the parameter type the builtin's own lowering needs.
///
/// A callable wrapper's parameters ARE the source element types: the descriptor case is
/// specialized to the array it will walk. A `Mixed` element therefore reached, say, `strtolower`'s
/// lowering, which needs a concrete string -- so the only way to keep the wrapper lowerable was to
/// refuse every gradual source up front (`callable_accepts_string_source`), and
/// `array_map('strtolower', $gradual)` compiled into a runtime abort:
/// `callback string does not name a supported callable`. php casts there, and so does this.
///
/// Only a SCALAR target is cast. A container or object parameter has no single cast, and the
/// builtins that take one already accept a gradual source through their own policy.
fn coerce_gradual_wrapper_operands(
    builder: &mut Builder<'_>,
    name: &str,
    sig: &FunctionSig,
    operands: Vec<ValueId>,
) -> Vec<ValueId> {
    let Some(declared) = crate::types::first_class_callable_builtin_sig(name) else {
        return operands;
    };
    // A builtin that reads its operands uncoerced validates the dynamic value itself
    // (`memory_get_usage()` rejects an array flag); a cast here would truthiness-convert it first.
    let uncoerced = crate::builtins::registry::lookup(name).is_some_and(|def| matches!(
        def.spec.semantics.argument_lowering,
        crate::builtins::semantics::BuiltinArgumentLowering::PreserveUncoerced
    ));
    operands
        .into_iter()
        .enumerate()
        .map(|(idx, operand)| {
            let source = sig.params.get(idx).map(|(_, ty)| ty.codegen_repr());
            let target = declared.params.get(idx).map(|(_, ty)| ty.codegen_repr());
            let (Some(PhpType::Mixed), Some(target)) = (source, target) else {
                return operand;
            };
            if !matches!(
                target,
                PhpType::Str | PhpType::Int | PhpType::Float | PhpType::Bool
            ) || (uncoerced && target == PhpType::Bool)
            {
                return operand;
            }
            if target == PhpType::Str && name.eq_ignore_ascii_case("mb_convert_variables") {
                // An owning cast: its persisted copy is the wrapper's to release after the call
                // (a bare `RuntimeCall` cast reads as scratch, whose release is a no-op).
                return builder
                    .emit(
                        Op::Cast,
                        vec![operand],
                        Some(Immediate::CastTarget(IrType::Str)),
                        IrType::Str,
                        PhpType::Str,
                        Ownership::Owned,
                    )
                    .unwrap_or(operand);
            }
            builder
                .emit(
                    Op::RuntimeCall,
                    vec![operand],
                    None,
                    wrapper_value_ir_type(&target),
                    target.clone(),
                    Ownership::for_php_type(&target),
                )
                .unwrap_or(operand)
        })
        .collect()
}

/// Returns whether a builtin's wrapper can state its result ownership for `return_ty`.
///
/// A builtin whose result aliases its arguments only on SOME paths has no single EIR ownership,
/// so no wrapper exists for it. A dispatch table over every builtin (an open runtime callable
/// name) skips those rather than failing the whole build on one it will never be asked for.
pub(crate) fn builtin_wrapper_result_is_representable(name: &str, return_ty: &PhpType) -> bool {
    crate::builtins::registry::lookup(name).is_some_and(|def| {
        wrapper_result_ownership(def.spec.semantics.result_ownership, return_ty, name).is_ok()
    })
}

/// Whether every parameter of the named builtin is a scalar, a string or a resource, per the
/// shared contract signature, so that no argument can be (or contain) the heap result.
///
/// A `Mixed` parameter counts as a resource only where the contract names it `context` or
/// `stream`: the signature says `mixed` because elephc has no resource type, not because the
/// builtin accepts arbitrary values there. Variadics are arrays and never qualify.
pub(crate) fn builtin_params_cannot_carry_result(name: &str) -> bool {
    crate::builtins::registry::lookup(name).is_some_and(|def| {
        def.variadic.is_none()
            && def.params.iter().all(|(param, ty)| match ty {
                PhpType::Int | PhpType::Float | PhpType::Str | PhpType::Bool | PhpType::Void => true,
                PhpType::Mixed => matches!(param.as_str(), "context" | "stream"),
                _ => false,
            })
    })
}

/// Maps a builtin's shared ownership contract onto its synthetic wrapper result.
fn wrapper_result_ownership(
    contract: crate::builtins::semantics::BuiltinResultOwnership,
    return_ty: &PhpType,
    name: &str,
) -> Result<Ownership> {
    use crate::builtins::semantics::BuiltinResultOwnership;
    if !Ownership::php_type_needs_lifetime_tracking(return_ty) {
        return Ok(Ownership::NonHeap);
    }
    match contract {
        BuiltinResultOwnership::Fresh => Ok(Ownership::Owned),
        BuiltinResultOwnership::Borrowed | BuiltinResultOwnership::Aliases(_) => {
            Ok(Ownership::Borrowed)
        }
        BuiltinResultOwnership::MayAliasArguments
            if return_ty.codegen_repr() == PhpType::Str =>
        {
            // String wrapper returns are persisted before the native C boundary,
            // so aliasing and fresh scratch paths share one borrowed EIR convention.
            Ok(Ownership::Borrowed)
        }
        BuiltinResultOwnership::MayAliasArguments
            if matches!(return_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
                && (name.eq_ignore_ascii_case("max") || name.eq_ignore_ascii_case("min")) =>
        {
            // The contract says `MayAliasArguments` because a string, object or array result can
            // borrow its operand's storage. A boxed `Mixed` answer is never that: `lower_min_max`
            // boxes the scalar it selected, and the container reduction materializes an
            // independent cell (`min_max_array`), so the box is the caller's alone. Exact for
            // these two; every other builtin that may alias still needs its own marker.
            Ok(Ownership::Owned)
        }
        BuiltinResultOwnership::MayAliasArguments if builtin_params_cannot_carry_result(name) => {
            // `MayAliasArguments` is the conservative default for a builtin nobody classified.
            // When no parameter can hold an array, object or boxed value, no operand can be the
            // result, so the answer is a value the runtime built: the caller owns it.
            Ok(Ownership::Owned)
        }
        BuiltinResultOwnership::MayAliasArguments => {
            Err(CodegenIrError::invalid_module(format!(
                "callable wrapper {} needs a runtime marker for path-dependent ownership of {:?}",
                name, return_ty
            )))
        }
        BuiltinResultOwnership::Independent if return_ty.codegen_repr() == PhpType::Str => {
            Ok(Ownership::Borrowed)
        }
        // A boxed `mixed` result (`preg_replace()` over operands that may be arrays, whose
        // callable wrapper answers `string|array|null`) is a cell the runtime call just built and
        // no argument backs: the wrapper's caller owns it, exactly as the direct call's result is.
        // Leaving it ambiguous dropped the builtin from every runtime-string dispatch table, so
        // `$replace = $cb ? 'preg_replace_callback' : 'preg_replace'; $replace(...)` (Symfony's
        // `ByteString::replaceMatches()`) had no descriptor target.
        BuiltinResultOwnership::Independent
            if matches!(return_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) =>
        {
            Ok(Ownership::Owned)
        }
        BuiltinResultOwnership::Independent | BuiltinResultOwnership::NonHeap => {
            Err(CodegenIrError::invalid_module(format!(
                "callable wrapper {} has ambiguous {:?} ownership for {:?}",
                name, contract, return_ty
            )))
        }
    }
}

/// EIR construction adapter used by synthetic builtin callable wrappers.
struct WrapperBuiltinLoweringContext<'a, 'f, 'd> {
    builder: &'a mut Builder<'f>,
    data: &'a mut WrapperData<'d>,
    strict_php: bool,
}

impl crate::builtins::semantics::BuiltinLoweringContext
    for WrapperBuiltinLoweringContext<'_, '_, '_>
{
    /// Returns PHP metadata attached to one synthetic-wrapper operand.
    fn value_php_type(&self, value: ValueId) -> PhpType {
        self.builder.value_php_type(value)
    }

    /// Reads the literal text of a `ConstStr` operand from the wrapper module's data pool.
    fn string_literal(&self, value: ValueId) -> Option<String> {
        let inst = self.builder.value_defining_instruction(value)?;
        let (Op::ConstStr, Some(Immediate::Data(data))) = (inst.op, inst.immediate.as_ref()) else {
            return None;
        };
        self.data.string_literal(*data)
    }

    /// Records that a forwarded string value owns nothing of its own.
    fn mark_value_borrowed(&mut self, value: ValueId) {
        self.builder.set_value_ownership(value, Ownership::Borrowed);
    }

    /// Rejects class-name interning because synthetic wrappers do not own the module data pool.
    fn intern_class_name(&mut self, _value: &str) -> crate::ir::DataId {
        panic!("static-only builtin lowering cannot intern class names in a callable wrapper")
    }

    /// Interns an ordinary string into the synthetic wrapper module's data pool.
    fn intern_string(&mut self, value: &str) -> crate::ir::DataId {
        self.data.string(value)
    }

    /// Emits one backend-neutral operation into the synthetic wrapper body.
    fn emit_value(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        php_type: PhpType,
        effects: crate::ir::Effects,
        span: Option<crate::span::Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        // Synthetic wrappers bypass AST lowering's final ownership analysis.
        // Allocation primitives still transfer their fresh owner to their consumer.
        let ownership = if matches!(op, Op::MixedBox | Op::ArrayNew | Op::HashNew) {
            Ownership::Owned
        } else {
            Ownership::for_php_type(&php_type)
        };
        let value = self
            .builder
            .emit_with_effects(
                op,
                operands,
                immediate,
                wrapper_value_ir_type(&php_type),
                php_type.clone(),
                ownership,
                effects,
                span,
            )
            .expect("builtin wrapper operation produces a value");
        crate::builtins::semantics::LoweredBuiltinValue { value }
    }

    /// Emits one void operation into the synthetic wrapper body.
    fn emit_void(
        &mut self,
        op: Op,
        operands: Vec<ValueId>,
        immediate: Option<Immediate>,
        effects: crate::ir::Effects,
        span: Option<crate::span::Span>,
    ) {
        self.builder.emit_with_effects(
            op,
            operands,
            immediate,
            IrType::Void,
            PhpType::Void,
            Ownership::NonHeap,
            effects,
            span,
        );
    }

    /// Emits one typed runtime operation into the synthetic wrapper body.
    fn emit_runtime_call(
        &mut self,
        target: crate::ir::RuntimeCallTarget,
        operands: Vec<ValueId>,
        php_type: PhpType,
        effects: crate::ir::Effects,
        span: Option<crate::span::Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let target = match target {
            crate::ir::RuntimeCallTarget::Function(target) => {
                crate::ir::RuntimeCallTarget::ProfiledFunction {
                    target,
                    arguments: crate::ir::RuntimeArgumentLayout::Values,
                    strict_php: self.strict_php,
                    strict_types: None,
                }
            }
            target => target,
        };
        self.emit_value(
            Op::RuntimeCall,
            operands,
            Some(Immediate::RuntimeCall(target)),
            php_type,
            effects,
            span,
        )
    }

    /// Emits a direct call to a declared PHP function from the synthetic wrapper body.
    ///
    /// A builtin whose semantic lowering composes a prelude helper (`array_rand` forwards to
    /// `__elephc_array_rand`) can then serve a runtime-selected callable, because the wrapper
    /// interns the callee name in the module data pool exactly like AST lowering does. The
    /// callee must be declared in the same module; the registry policy that admits dynamic
    /// dispatch is what guarantees reachability retained it.
    fn emit_user_call(
        &mut self,
        name: &str,
        operands: Vec<ValueId>,
        php_type: PhpType,
        span: Option<crate::span::Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        // A call generated here bypasses the `func_args::desugar` AST rewrite; when the
        // callee carries the hidden surplus-argument collector, supply an empty one.
        let mut operands = operands;
        let callee_sig = self
            .data
            .functions()
            .iter()
            .find(|function| {
                crate::names::php_symbol_key(&function.name)
                    == crate::names::php_symbol_key(name)
            })
            .and_then(|function| function.signature.as_ref());
        let collects_surplus = callee_sig.is_some_and(crate::func_args::sig_collects_surplus_args);
        let collects_count = callee_sig.is_some_and(crate::func_args::sig_collects_optional_arg_count);
        let mut collector = None;
        if collects_surplus {
            let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
            let empty = self.emit_value(
                Op::ArrayNew,
                Vec::new(),
                Some(Immediate::Capacity(0)),
                array_ty,
                Op::ArrayNew.default_effects(),
                span,
            );
            if collects_count {
                let count = self.emit_value(
                    Op::ConstI64,
                    Vec::new(),
                    Some(Immediate::I64(operands.len() as i64)),
                    PhpType::Int,
                    Op::ConstI64.default_effects(),
                    span,
                );
                let boxed = self.emit_value(
                    Op::MixedBox,
                    vec![count.value],
                    None,
                    PhpType::Mixed,
                    Op::MixedBox.default_effects(),
                    span,
                );
                self.emit_void(
                    Op::ArrayPush,
                    vec![empty.value, boxed.value],
                    None,
                    Op::ArrayPush.default_effects(),
                    span,
                );
                self.emit_void(
                    Op::Release,
                    vec![boxed.value],
                    None,
                    Op::Release.default_effects(),
                    span,
                );
            }
            // The helper can throw (array_rand's ValueError/TypeError). Register the collector
            // with the exception guard chain so a caught failure releases it; the normal path
            // unguards and releases it below.
            let anchor = self.emit_value(
                Op::ConstI64,
                Vec::new(),
                Some(Immediate::I64(0)),
                PhpType::Int,
                Op::ConstI64.default_effects(),
                span,
            );
            let guard = self.emit_value(
                Op::RuntimeCall,
                vec![empty.value, anchor.value],
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionGuardOwned,
                )),
                PhpType::Int,
                crate::ir::Effects::WRITES_GLOBAL,
                span,
            );
            collector = Some((empty.value, guard.value));
            operands.push(empty.value);
        }
        let data = self.data.function_name(name);
        let result = self.emit_value(
            Op::Call,
            operands,
            Some(Immediate::Data(data)),
            php_type,
            Op::Call.default_effects(),
            span,
        );
        if let Some((collector, guard)) = collector {
            self.emit_void(
                Op::RuntimeCall,
                vec![guard],
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionUnguardOwned,
                )),
                crate::ir::Effects::WRITES_GLOBAL,
                span,
            );
            self.emit_void(
                Op::Release,
                vec![collector],
                None,
                Op::Release.default_effects(),
                span,
            );
        }
        result
    }

    /// Guards each lowering-owned box with the exception chain for the call (the surplus
    /// collector's model), so a caught helper failure releases it; the normal path unguards
    /// and releases it.
    fn emit_user_call_owning(
        &mut self,
        name: &str,
        operands: Vec<ValueId>,
        owned: &[ValueId],
        php_type: PhpType,
        span: Option<crate::span::Span>,
    ) -> crate::builtins::semantics::LoweredBuiltinValue {
        let mut guards = Vec::new();
        for value in owned {
            let anchor = self.emit_value(
                Op::ConstI64,
                Vec::new(),
                Some(Immediate::I64(0)),
                PhpType::Int,
                Op::ConstI64.default_effects(),
                span,
            );
            let guard = self.emit_value(
                Op::RuntimeCall,
                vec![*value, anchor.value],
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionGuardOwned,
                )),
                PhpType::Int,
                crate::ir::Effects::WRITES_GLOBAL,
                span,
            );
            guards.push(guard.value);
        }
        let result = crate::builtins::semantics::BuiltinLoweringContext::emit_user_call(
            self, name, operands, php_type, span,
        );
        for guard in guards.into_iter().rev() {
            self.emit_void(
                Op::RuntimeCall,
                vec![guard],
                Some(Immediate::RuntimeCall(
                    crate::ir::RuntimeCallTarget::ExceptionUnguardOwned,
                )),
                crate::ir::Effects::WRITES_GLOBAL,
                span,
            );
        }
        for value in owned {
            self.emit_void(Op::Release, vec![*value], None, Op::Release.default_effects(), span);
        }
        result
    }

    /// A wrapper's operands are its own parameters, never a caller's locals, so there is
    /// no by-reference output to write; the composing builtin reports the failure.
    fn store_operand_local(
        &mut self,
        _operand: ValueId,
        _value: ValueId,
        _php_type: PhpType,
        _span: Option<crate::span::Span>,
    ) -> bool {
        false
    }
}

/// Converts callable signature params into EIR function params with matching ABI/local slots.
pub(super) fn wrapper_function_params(sig: &FunctionSig) -> Vec<FunctionParam> {
    sig.params
        .iter()
        .enumerate()
        .map(|(idx, (name, php_type))| FunctionParam {
            name: name.clone(),
            ir_type: wrapper_value_ir_type(php_type),
            php_type: php_type.clone(),
            by_ref: sig.ref_params.get(idx).copied().unwrap_or(false),
            variadic: sig.variadic.as_deref() == Some(name.as_str()),
        })
        .collect()
}

/// Emits `LoadLocal` operands for every wrapper parameter.
pub(super) fn wrapper_param_operands(builder: &mut Builder<'_>, sig: &FunctionSig) -> Vec<ValueId> {
    sig.params
        .iter()
        .enumerate()
        .map(|(idx, (_, php_type))| {
            builder.emit_load_local(
                LocalSlotId::from_raw(idx as u32),
                wrapper_value_ir_type(php_type),
                php_type.clone(),
            )
        })
        .collect()
}

/// Returns a materializable PHP type for wrapper return values.
pub(super) fn wrapper_return_php_type(php_type: &PhpType) -> PhpType {
    match php_type.codegen_repr() {
        PhpType::Never => PhpType::Void,
        other => other,
    }
}

/// Returns EIR return storage for a wrapper function signature.
pub(super) fn wrapper_return_ir_type(php_type: &PhpType) -> IrType {
    match php_type.codegen_repr() {
        PhpType::Void | PhpType::Never => IrType::Void,
        other => IrType::from_php(&other),
    }
}

/// Returns EIR value storage for wrapper params and call results.
pub(super) fn wrapper_value_ir_type(php_type: &PhpType) -> IrType {
    match php_type.codegen_repr() {
        PhpType::Void | PhpType::Never => IrType::I64,
        other => IrType::from_php(&other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No builtin whose callable wrapper can be built may fail with "needs a runtime marker":
    /// a builtin whose parameters cannot carry its result is classified from its signature, so a
    /// newly added array-returning scalar-input builtin cannot reintroduce the build failure.
    /// Builtins that really can alias an operand (`array_*` over a container) are excluded by
    /// the existing explicit classification, not by this walk's allowance.
    #[test]
    fn no_wrapped_builtin_needs_a_runtime_marker_when_its_signature_cannot_alias() {
        let mut offenders = Vec::new();
        for name in crate::builtins::registry::names() {
            let Some(def) = crate::builtins::registry::lookup(name) else { continue };
            let Some(sig) = crate::types::first_class_callable_builtin_sig(name) else { continue };
            let return_ty = crate::types::callable_wrapper_sig(&sig).return_type;
            if let Err(err) = wrapper_result_ownership(
                def.spec.semantics.result_ownership,
                &return_ty,
                name,
            ) {
                if format!("{err:?}").contains("runtime marker") && builtin_params_cannot_carry_result(name) {
                    offenders.push(name);
                }
            }
        }
        assert!(offenders.is_empty(), "{offenders:?}");
    }

    /// The public callable signature stays at two PHP arguments while the clone wrapper alone
    /// consumes the descriptor invoker's trailing invocation-scope id.
    #[test]
    fn clone_callable_wrapper_consumes_hidden_invocation_scope_on_all_targets() {
        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut module = crate::ir::Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let sig = crate::builtins::registry::first_class_callable_sig("clone").unwrap();
            let wrapper = build_runtime_call_wrapper_function(
                WrapperData::Owned(&mut module),
                "clone_scope_probe",
                "clone",
                &sig,
                RuntimeCallWrapperKind::Builtin { strict_php: false, reports_deprecation: false },
            )
            .unwrap();
            assert_eq!(sig.params.len(), 2, "{target}");
            assert_eq!(wrapper.signature.as_ref().unwrap().params.len(), 2, "{target}");
            assert_eq!(wrapper.params.len(), 3, "{target}");
            assert_eq!(wrapper.params[2].name, "__elephc_invocation_scope", "{target}");
            let call = wrapper
                .instructions
                .iter()
                .find(|inst| {
                    matches!(
                        inst.immediate,
                        Some(Immediate::RuntimeCall(
                            crate::ir::RuntimeCallTarget::ProfiledFunction {
                                target: crate::ir::RuntimeFnId::CloneWith,
                                ..
                            }
                        ))
                    )
                })
                .expect("clone wrapper RuntimeCall");
            assert_eq!(call.operands.len(), 3, "{target}");
            assert_eq!(wrapper.value(call.operands[2]).unwrap().php_type, PhpType::Int);
        }
    }

    /// The callable signature and wrapper keep `debug_backtrace()` as a raw PHP array.
    #[test]
    fn debug_backtrace_callable_wrapper_preserves_array_storage() {
        let expected = PhpType::Array(Box::new(PhpType::Mixed));
        let sig = crate::builtins::registry::first_class_callable_sig("debug_backtrace").unwrap();
        assert_eq!(sig.return_type, expected);

        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut module = crate::ir::Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let wrapper = build_runtime_call_wrapper_function(
                WrapperData::Owned(&mut module),
                "debug_backtrace_array_probe",
                "debug_backtrace",
                &sig,
                RuntimeCallWrapperKind::Builtin { strict_php: false, reports_deprecation: false },
            ).unwrap();
            assert_eq!(wrapper.return_php_type, expected, "{target}");
            assert_eq!(
                wrapper.return_type,
                IrType::Heap(crate::ir::IrHeapKind::Array),
                "{target}",
            );

            let result = wrapper.instructions.iter()
                .find(|inst| inst.op == Op::CoreBuiltin)
                .and_then(|inst| inst.result)
                .expect("debug_backtrace wrapper must emit one Core builtin result");
            let value = wrapper.value(result).expect("Core builtin result value");
            assert_eq!(value.php_type, expected, "{target}");
            assert_eq!(
                value.ir_type,
                IrType::Heap(crate::ir::IrHeapKind::Array),
                "{target}",
            );
        }
    }

    /// GC wrappers transfer all fresh cells instead of retaining them again at each hash insert.
    #[test]
    fn gc_status_callable_wrapper_marks_all_allocations_owned() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut module = crate::ir::Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let sig = crate::builtins::registry::first_class_callable_sig("gc_status").unwrap();
            let wrapper = build_runtime_call_wrapper_function(
                WrapperData::Owned(&mut module), "gc_status_owner_probe", "gc_status", &sig,
                RuntimeCallWrapperKind::Builtin { strict_php: false, reports_deprecation: false },
            ).unwrap();
            let allocations: Vec<_> = wrapper.instructions.iter()
                .filter(|inst| matches!(inst.op, Op::HashNew | Op::MixedBox))
                .collect();
            assert_eq!(allocations.len(), 14, "{target}");
            for allocation in allocations {
                assert_eq!(allocation.result_ownership, Ownership::Owned, "{target}: {:?}", allocation.op);
                assert_eq!(wrapper.value(allocation.result.unwrap()).unwrap().ownership, Ownership::Owned);
            }
            assert!(wrapper.instructions.iter().any(|inst| inst.op == Op::Release), "{target}");
        }
    }

    /// A wrapper whose body only names data the module already interned is built against the
    /// module as it stands -- no copy -- and comes out identical to the copied build; one that
    /// needs a new entry reports the miss so the caller falls back to a private copy. Copying the
    /// whole module per wrapper was over half of the Laravel and Symfony codegen phase.
    #[test]
    fn read_only_wrapper_build_matches_the_owned_build_or_reports_a_miss() {
        let target = crate::codegen::platform::Target::parse("macos-aarch64").unwrap();
        let sig = FunctionSig { decl_line: 0,
            params: vec![("value".to_string(), PhpType::Int)],
            param_type_exprs: vec![None],
            param_attributes: vec![Vec::new()],
            defaults: vec![None],
            return_type: PhpType::Int,
            declared_return: true,
            by_ref_return: false,
            ref_params: vec![false],
            declared_params: vec![true],
            variadic: None,
            deprecation: None,
            is_generator: false,
        };
        let mut owned_module = crate::ir::Module::new(target);
        let owned = build_runtime_call_wrapper_function(
            WrapperData::Owned(&mut owned_module),
            "extern_probe",
            "probe_extern",
            &sig,
            RuntimeCallWrapperKind::Extern,
        )
        .unwrap();

        let mut missed = false;
        let fresh = crate::ir::Module::new(target);
        build_runtime_call_wrapper_function(
            WrapperData::ReadOnly { module: &fresh, missed: &mut missed },
            "extern_probe",
            "probe_extern",
            &sig,
            RuntimeCallWrapperKind::Extern,
        )
        .unwrap();
        assert!(missed, "an extern name the module never interned must be reported");

        let mut missed = false;
        let read_only = build_runtime_call_wrapper_function(
            WrapperData::ReadOnly { module: &owned_module, missed: &mut missed },
            "extern_probe",
            "probe_extern",
            &sig,
            RuntimeCallWrapperKind::Extern,
        )
        .unwrap();
        assert!(!missed);
        assert_eq!(format!("{:?}", read_only.instructions), format!("{:?}", owned.instructions));
    }

    /// Every builtin deprecated under the PHP 8.6 profile raises its deprecation from the
    /// callable wrapper, and the eval-bridge variant leaves it to Magician.
    #[test]
    fn deprecated_builtin_wrappers_raise_the_contract_deprecation() {
        let previous = (crate::codegen::compile_php_version(), crate::codegen_support::compile_is_web_sapi());
        crate::codegen_support::set_compile_profile(crate::web_prelude::PhpVersion::Php86, false);
        let deprecated: Vec<&str> = crate::builtins::registry::names()
            .filter(|name| {
                crate::builtins::registry::lookup(name).is_some_and(|def| {
                    crate::builtins::registry::active_deprecation_message(
                        def,
                        crate::web_prelude::PhpVersion::Php86,
                    )
                    .is_some()
                })
            })
            .collect();
        for name in ["utf8_encode", "utf8_decode", "doubleval", "metaphone", "strcoll"] {
            assert!(deprecated.contains(&name), "{name} is not a deprecated registry builtin");
        }
        let raises = |wrapper: &Function| {
            wrapper.instructions.iter().any(|inst| {
                inst.op == Op::CoreBuiltin
                    && inst.immediate
                        == Some(Immediate::I64(crate::ir::CoreBuiltinOp::BuiltinDeprecated.as_i64()))
            })
        };
        for name in deprecated {
            let sig = crate::builtins::registry::first_class_callable_sig(name).unwrap();
            for reports_deprecation in [true, false] {
                let mut module = crate::ir::Module::new(crate::codegen::platform::Target::parse("linux-x86_64").unwrap());
                let wrapper = build_runtime_call_wrapper_function(
                    WrapperData::Owned(&mut module),
                    "deprecated_builtin_probe",
                    name,
                    &sig,
                    RuntimeCallWrapperKind::Builtin { strict_php: false, reports_deprecation },
                )
                .unwrap();
                assert_eq!(raises(&wrapper), reports_deprecation, "{name}");
            }
        }
        crate::codegen_support::set_compile_profile(previous.0, previous.1);
    }

    /// A closed-world build never emits the eval-scope wrapper of a builtin it cannot interpret,
    /// while an ordinary build keeps it (the demo linked eleven undefined eval symbols through
    /// `extract`'s wrapper before this predicate existed).
    #[test]
    fn interpreter_only_builtin_wrappers_are_recognized_only_without_the_interpreter() {
        let mut module = crate::ir::Module::new(
            crate::codegen::platform::Target::parse("linux-x86_64").unwrap(),
        );
        for name in ["extract", "highlight_file", "spl_autoload_register"] {
            assert!(
                !builtin_callable_wrapper_needs_interpreter(&module, name),
                "{name}: a module with the interpreter keeps its wrapper"
            );
        }
        module.no_interpreter = true;
        for name in ["extract", "highlight_file", "spl_autoload_register"] {
            assert!(
                builtin_callable_wrapper_needs_interpreter(&module, name),
                "{name}: a closed-world module has no eval scope for it"
            );
        }
        assert!(!builtin_callable_wrapper_needs_interpreter(&module, "strlen"));
    }
}
