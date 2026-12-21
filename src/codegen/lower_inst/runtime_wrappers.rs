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
        // A transform that persists its result (`strtoupper`) must not be copied again here.
        let owns_string_return = sig.return_type.codegen_repr() == PhpType::Str
            && super::builtin_returns_owned_string(name);
        return emit_runtime_callable_invoker_with_string_owner(ctx, sig, &[], owns_string_return,
            builtin_uses_prepared_callable_body(name, ctx.module.semantic_profile));
    };
    if operation == elephc_builtin_contract::RuntimeBuiltinId::MbConvertVariables {
        let label = ctx.next_global_label("callable_invoker");
        let defaults = crate::codegen::runtime_callable_invoker::resolve_invoker_defaults(
            ctx.module, None, sig,
        );
        let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
            semantic_profile: ctx.module.semantic_profile,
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
        semantic_profile: ctx.module.semantic_profile,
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
    emit_runtime_callable_invoker_named(
        ctx, sig, captures, owns_string_return, php_return_status, current_class, None,
    )
}

/// Shared body of the user-callable invoker emitters; `guard_callee` overrides the descriptor
/// name in scalar-parameter errors.
fn emit_runtime_callable_invoker_named(
    ctx: &mut FunctionContext<'_>,
    sig: &FunctionSig,
    captures: &[(String, PhpType, bool)],
    owns_string_return: bool,
    php_return_status: bool,
    current_class: Option<&str>,
    guard_callee: Option<&str>,
) -> String {
    ctx.shared.callable_argument_normalizer |=
        crate::codegen::runtime_callable_invoker::needs_callable_argument_normalizer(sig);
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
    if let Some(label) = ctx.shared.runtime_callable_invoker(
        sig, captures, owns_string_return, php_return_status, &defaults, scalar_guarded,
        guard_callee.as_deref(),
    ) {
        return label;
    }
    let label = ctx.next_global_label("callable_invoker");
    let invoker = super::super::runtime_callable_invoker::RuntimeCallableInvoker {
        semantic_profile: ctx.module.semantic_profile,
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
    // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused.
    let scope = ctx.emitter.begin_out_of_line();
    super::super::runtime_callable_invoker::emit_runtime_callable_invoker(ctx.emitter, ctx.data, &invoker);
    ctx.emitter.end_out_of_line(scope);
    ctx.shared
        .cache_runtime_callable_invoker(
            sig, captures, owns_string_return, php_return_status, &defaults, scalar_guarded,
            guard_callee.as_deref(), &label,
        );
    label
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
    super::emit_invoker_refuse_argument_helper(ctx);
    if !strict_only && guarded.iter().any(|ty| matches!(ty, PhpType::Int | PhpType::Float)) {
        super::scalar_param_guard::emit_invoker_numeric_param_helpers(ctx);
    }
    Some(crate::codegen::runtime_callable_invoker::InvokerScalarGuards {
        stringable: super::objects::classify_named_target(ctx, "Stringable"),
        eval_bridge: ctx.module.required_runtime_features.eval_bridge,
        callee: callee.map(str::to_string),
        strict_only,
    })
}

/// Emits a synthetic EIR builtin wrapper so callable descriptors can use the PHP ABI.
///
/// The wrapper raises the builtin's contract deprecation, since every dynamic call form
/// (first-class callable, string or array callable, callback) enters it.
pub(in crate::codegen) fn emit_runtime_builtin_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    php_only: bool,
) -> Result<String> {
    emit_runtime_call_wrapper_inline(
        ctx,
        name,
        sig,
        RuntimeCallWrapperKind::Builtin {
            php_only,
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
    php_only: bool,
) -> Result<String> {
    emit_runtime_call_wrapper_inline(
        ctx,
        name,
        sig,
        RuntimeCallWrapperKind::Builtin { php_only, reports_deprecation: false },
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
    Builtin { php_only: bool, reports_deprecation: bool },
    Extern,
}

/// Emits a synthetic EIR wrapper that forwards PHP-ABI descriptor entry calls.
fn emit_runtime_call_wrapper_inline(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<String> {
    let cached = match kind {
        RuntimeCallWrapperKind::Builtin { php_only, reports_deprecation } => {
            ctx.shared.runtime_builtin_wrapper(name, sig, php_only, reports_deprecation)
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
    let label = ctx.next_global_label(label_prefix);
    // Reserve the label before lowering the synthetic body. A callable-taking builtin
    // can itself require the open runtime callable table while its wrapper is being
    // emitted. Publishing the reservation here makes that recursion reuse this entry
    // instead of recursively cloning and lowering the same wrapper forever.
    match kind {
        RuntimeCallWrapperKind::Builtin { php_only, reports_deprecation } => {
            ctx.shared.cache_runtime_builtin_wrapper(
                name,
                sig,
                php_only,
                reports_deprecation,
                &label,
            )
        }
        RuntimeCallWrapperKind::Extern => {
            ctx.shared.cache_runtime_extern_wrapper(name, sig, &label)
        }
    }
    let mut wrapper_module = ctx.shared.take_wrapper_module(ctx.module);
    let wrapper = build_runtime_call_wrapper_function(&mut wrapper_module, &label, name, sig, kind)?;
    ctx.shared.record_generated_runtime_features(&wrapper);
    // Out of line, not spliced into the function that first needed it: see
    // `Emitter::begin_out_of_line` for the branch-range failure that splicing caused.
    let scope = ctx.emitter.begin_out_of_line();
    let emitted = super::super::block_emit::emit_synthetic_function_with_label(
        &wrapper_module,
        &wrapper,
        &label,
        ctx.emitter,
        ctx.data,
        ctx.shared,
        false,
    );
    // Closed on the error path too: the scope holds the caller's text, and returning early with
    // it would drop everything the caller had emitted so far.
    ctx.emitter.end_out_of_line(scope);
    ctx.shared.recycle_wrapper_module(wrapper_module);
    emitted?;
    Ok(label)
}

/// Keeps wrapper construction and descriptor return ownership on the same full PHP-body contract.
fn builtin_uses_prepared_callable_body(name: &str, profile: elephc_semantics::SemanticProfile) -> bool {
    if crate::builtins::proc::callable_takes_boxed_operands(name) {
        return true;
    }
    crate::builtins::registry::lookup(name).is_some_and(|def| {
        use crate::builtins::semantics::*;
        matches!(def.spec.semantics.callable, BuiltinCallablePolicy::Prepared(_))
            || profile.contains(elephc_semantics::StrictFeature::Comparisons)
                && def.spec.comparison_policy().is_some()
            || matches!(def.spec.semantics.argument_lowering, BuiltinArgumentLowering::WeakStringUnion { .. })
            || matches!(def.spec.semantics.runtime_functions, BuiltinRuntimeFunctions::One(target)
                if target.callable_wrapper_reads_caller_strict_types())
            || def.spec.semantics.runtime_functions == BuiltinRuntimeFunctions::None
                && matches!(def.spec.semantics.lowering, BuiltinLowering::Eir(_))
                && elephc_builtin_contract::lookup(name)
                    .is_some_and(|contract| contract.module == elephc_builtin_contract::PhpModule::Gmp)
    })
}

/// Builds the EIR body for a PHP-ABI wrapper around a builtin or extern call.
fn build_runtime_call_wrapper_function(
    module: &mut Module,
    label: &str,
    name: &str,
    sig: &FunctionSig,
    kind: RuntimeCallWrapperKind,
) -> Result<Function> {
    if let RuntimeCallWrapperKind::Builtin { php_only, reports_deprecation } = kind {
        if builtin_uses_prepared_callable_body(name, module.semantic_profile) {
            let function = crate::ir_lower::lower_prepared_builtin_callable(
                module, label, name, sig, php_only, reports_deprecation,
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
            let function = crate::ir_lower::lower_array_merge_callable(module, label, sig, php_only);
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
            let function = crate::ir_lower::lower_boxed_usort_callable(module, label, sig, php_only);
            crate::ir::validate_function(&function).map_err(|error| {
                CodegenIrError::invalid_module(format!("boxed sort callable wrapper: {error:?}"))
            })?;
            return Ok(function);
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

    let data = module.data.intern_function_name(name);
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
    let result = match kind {
        RuntimeCallWrapperKind::Builtin { php_only, reports_deprecation } => {
            let def = crate::builtins::registry::lookup(name).ok_or_else(|| {
                CodegenIrError::invalid_module(format!(
                    "callable wrapper {} is not registry-backed",
                    name,
                ))
            })?;
            let deprecation = reports_deprecation
                .then(|| {
                    crate::builtins::registry::active_deprecation_message(
                        def,
                        crate::codegen::compile_php_version(),
                    )
                })
                .flatten();
            if let Some(message) = deprecation {
                emit_wrapper_builtin_deprecation(&mut builder, &mut module.data, &message);
            }
            let mut lowering = WrapperBuiltinLoweringContext {
                builder: &mut builder,
                data: &mut module.data,
                functions: &module.functions,
                php_only,
                semantic_profile: module.semantic_profile,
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
            let ownership = wrapper_result_ownership(
                def.spec.semantics.result_ownership,
                &return_php_type,
                name,
            )?;
            builder.set_value_ownership(result, ownership);
            Some(result)
        }
        RuntimeCallWrapperKind::Extern => {
            let result = builder.emit(
                Op::ExternCall,
                operands,
                Some(Immediate::Data(data)),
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
    data: &mut crate::ir::DataPool,
    message: &str,
) {
    let message = data.intern_string(message);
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
        BuiltinResultOwnership::MayAliasArguments => {
            Err(CodegenIrError::invalid_module(format!(
                "callable wrapper {} needs a runtime marker for path-dependent ownership of {:?}",
                name, return_ty
            )))
        }
        BuiltinResultOwnership::Independent if return_ty.codegen_repr() == PhpType::Str => {
            Ok(Ownership::Borrowed)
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
struct WrapperBuiltinLoweringContext<'a, 'f> {
    builder: &'a mut Builder<'f>,
    data: &'a mut crate::ir::DataPool,
    /// Lowered functions, for the callee signature a generated wrapper call must match.
    functions: &'a [crate::ir::Function],
    php_only: bool,
    semantic_profile: elephc_semantics::SemanticProfile,
}

impl crate::builtins::semantics::BuiltinLoweringContext
    for WrapperBuiltinLoweringContext<'_, '_>
{
    /// Uses the containing module's profile rather than a permissive synthetic default.
    fn semantic_profile(&self) -> elephc_semantics::SemanticProfile { self.semantic_profile }

    /// Synthetic callable bodies implement public builtin contracts despite being generated code.
    fn source_mode(&self) -> crate::source::SourceMode { crate::source::SourceMode::Php }

    /// Refuses graph lowering in the flat adapter, which Prepared descriptors bypass explicitly.
    fn emit_numeric_binary(
        &mut self, _left: ValueId, _operation: crate::parser::ast::BinOp, _right: ValueId,
        _source_mode: crate::source::SourceMode, _span: crate::span::Span,
    ) -> std::result::Result<crate::builtins::semantics::LoweredBuiltinValue, crate::builtins::semantics::BuiltinLoweringError> {
        Err(crate::builtins::semantics::BuiltinLoweringError::new("numeric operator graphs require a prepared builtin wrapper"))
    }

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
        self.data.strings.get(data.as_raw() as usize).cloned()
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
        self.data.intern_string(value)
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
                    php_only: self.php_only,
                    strict_types: None,
                    strict_comparisons: self.semantic_profile.contains(elephc_semantics::StrictFeature::Comparisons),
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
            .functions
            .iter()
            .find(|function| {
                crate::names::php_symbol_key(&function.name)
                    == crate::names::php_symbol_key(name)
            })
            .and_then(|function| function.signature.as_ref());
        let mut collector = None;
        if callee_sig.is_some_and(crate::func_args::sig_collects_surplus_args) {
            let array_ty = PhpType::Array(Box::new(PhpType::Mixed));
            let empty = self.emit_value(
                Op::ArrayNew,
                Vec::new(),
                Some(Immediate::Capacity(0)),
                array_ty,
                Op::ArrayNew.default_effects(),
                span,
            );
            if callee_sig.is_some_and(crate::func_args::sig_collects_optional_arg_count) {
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
        let data = self.data.intern_function_name(name);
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
            let mut module = Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let sig = crate::builtins::registry::first_class_callable_sig("clone").unwrap();
            let wrapper = build_runtime_call_wrapper_function(
                &mut module,
                "clone_scope_probe",
                "clone",
                &sig,
                RuntimeCallWrapperKind::Builtin { php_only: false, reports_deprecation: false },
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
            let mut module = Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let wrapper = build_runtime_call_wrapper_function(
                &mut module,
                "debug_backtrace_array_probe",
                "debug_backtrace",
                &sig,
                RuntimeCallWrapperKind::Builtin { php_only: false, reports_deprecation: false },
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
            let mut module = Module::new(crate::codegen::platform::Target::parse(target).unwrap());
            let sig = crate::builtins::registry::first_class_callable_sig("gc_status").unwrap();
            let wrapper = build_runtime_call_wrapper_function(
                &mut module, "gc_status_owner_probe", "gc_status", &sig,
                RuntimeCallWrapperKind::Builtin { php_only: false, reports_deprecation: false },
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
    /// Strict comparison descriptors share the full body and hidden caller scope on every target.
    #[test]
    fn strict_comparison_callable_wrappers_keep_guards_on_all_targets() {
        for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            for selected in [false, true] {
                for name in ["in_array", "sort"] {
                    let mut module = Module::new(crate::codegen::platform::Target::parse(target).unwrap());
                    module.semantic_profile = elephc_semantics::SemanticProfile::PERMISSIVE
                        .with(elephc_semantics::StrictFeature::Comparisons, selected);
                    let sig = crate::builtins::registry::first_class_callable_sig_with_semantics(name,
                        module.semantic_profile).unwrap();
                    let sig = runtime_builtin_wrapper_sig(name, &sig);
                    let wrapper = build_runtime_call_wrapper_function(&mut module, "comparison_wrapper", name,
                        &sig, RuntimeCallWrapperKind::Builtin { php_only: false, reports_deprecation: false }).unwrap();
                    crate::ir::validate_function(&wrapper).unwrap();
                    assert_eq!(wrapper.flags.is_builtin_contract_wrapper, selected, "{target} {name}");
                    assert_eq!(wrapper.params.len(), sig.params.len() + usize::from(selected), "{target} {name}");
                    assert_eq!(module.data.strings.iter().any(|message|
                        message.contains("--strict-comparisons:")), selected, "{target} {name}");
                }
            }
        }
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
                let mut module = Module::new(crate::codegen::platform::Target::parse("linux-x86_64").unwrap());
                let wrapper = build_runtime_call_wrapper_function(
                    &mut module,
                    "deprecated_builtin_probe",
                    name,
                    &sig,
                    RuntimeCallWrapperKind::Builtin { php_only: false, reports_deprecation },
                )
                .unwrap();
                assert_eq!(raises(&wrapper), reports_deprecation, "{name}");
            }
        }
        crate::codegen_support::set_compile_profile(previous.0, previous.1);
    }
}
