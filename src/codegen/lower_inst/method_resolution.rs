//! Purpose:
//! Resolves method targets and stores direct or dynamic call results.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()` and sibling lowering helpers.
//!
//! Key details:
//! - Preserves EIR ownership, ABI ordering, runtime symbols, and target-aware lowering.

use super::*;
use crate::codegen::emit::Emitter;

/// Resolves method implementation class, canonical key, return type, and ABI arity.
pub(super) fn resolve_method_call_target(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_name: &str,
    operand_count: usize,
) -> Result<MethodCallTarget> {
    let normalized = class_name.trim_start_matches('\\');
    let class_info = ctx.module.class_infos.get(normalized).ok_or_else(|| {
        CodegenIrError::unsupported(format!("method call on unknown class {}", normalized))
    })?;
    let method_key = php_symbol_key(method_name);
    let callee_sig = class_info.methods.get(&method_key).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "method call to unknown method {}::{}",
            normalized, method_name
        ))
    })?;
    let physical_args = callee_sig.params.len() + 1;
    let (call_sig, source_abi) = if operand_count == physical_args {
        (
            callee_sig.clone(),
            !crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(
                callee_sig,
            ),
        )
    } else {
        let source = crate::codegen_support::source_method_adapters::source_visible_signature(
            callee_sig,
        )
        .map_err(CodegenIrError::unsupported)?;
        if operand_count != source.params.len() + 1 {
            return Err(CodegenIrError::unsupported(format!(
                "method call to {}::{} with {} operands for {} physical or {} source ABI params",
                normalized,
                method_name,
                operand_count,
                physical_args,
                source.params.len() + 1
            )));
        }
        (source, true)
    };
    if source_abi {
        let actual = class_info.methods.get(&method_key).expect("method signature exists");
        crate::codegen_support::source_method_adapters::plan_method_abi(&call_sig, actual)
            .map_err(CodegenIrError::unsupported)?;
    }
    if operand_count != call_sig.params.len() + 1 {
        return Err(CodegenIrError::unsupported(format!(
            "method call to {}::{} has an unresolved ABI shape",
            normalized, method_name
        )));
    }
    let impl_class = class_info
        .method_impl_classes
        .get(&method_key)
        .cloned()
        .unwrap_or_else(|| normalized.to_string());
    let dynamic_slot = class_info.vtable_slots.get(&method_key).copied();
    let has_direct_body = class_method_already_emitted(ctx, &impl_class, &method_key, false);
    if !has_direct_body && dynamic_slot.is_none() {
        return Err(CodegenIrError::unsupported(format!(
            "method call to {}::{} without an emitted EIR method body",
            impl_class, method_name
        )));
    }
    // Object-argument variance can change the instantiation without an inheritance edge.
    // Scalar arguments cannot widen in place and retain the ordinary final-class proof.
    let fixed_instantiation = crate::generics::dispatch::has_fixed_instantiation(normalized);
    // A final receiver with a fixed instantiation cannot select an override.
    // Keep the vtable fallback when this module has no directly callable EIR body.
    let dynamic_slot = if has_direct_body
        && fixed_instantiation
        && (class_info.is_final || class_info.final_methods.contains(&method_key))
    {
        None
    } else {
        dynamic_slot
    };
    Ok(MethodCallTarget {
        impl_class,
        method_key,
        dynamic_slot,
        params: call_sig
            .params
            .iter()
            .map(|(_, ty)| ty.codegen_repr())
            .collect(),
        ref_params: call_sig.ref_params.clone(),
        return_ty: callee_sig.return_type.clone(),
        by_ref_return: callee_sig.by_ref_return,
        source_abi,
    })
}

/// Reports whether literal guards need a runtime signature or declaring-class diagnostic.
///
/// Object-only variance preserves final literal parameters, but the actual generic
/// instantiation still supplies the class name in an argument TypeError.
pub(super) fn method_requires_runtime_literal_guards(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    target: &MethodCallTarget,
) -> bool {
    let normalized = class_name.trim_start_matches('\\');
    target.dynamic_slot.is_some()
        && (normalized.contains('<') || ctx.module.class_infos.get(normalized).is_none_or(|class| {
            !class.is_final && !class.final_methods.contains(&target.method_key)
        }))
}

/// Emits an indirect instance call through either the physical or source-ABI vtable.
pub(super) fn emit_dynamic_instance_method_call_with_abi(
    ctx: &mut FunctionContext<'_>,
    slot: usize,
    target: &MethodCallTarget,
) -> Result<()> {
    let reference_entries = super::reference_return_dispatch::entries(
        ctx, &target.impl_class, &target.method_key, target.by_ref_return,
        crate::codegen_support::source_method_adapters::MethodKind::Instance, target.source_abi,
    )?;
    let class_id_reg = abi::temp_int_reg(ctx.emitter.target);
    let dispatch_reg = abi::symbol_scratch_reg(ctx.emitter);
    abi::emit_load_from_address(
        ctx.emitter,
        class_id_reg,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        0,
    );
    let table = if target.source_abi {
        "_class_source_vtable_ptrs"
    } else {
        "_class_vtable_ptrs"
    };
    abi::emit_symbol_address(ctx.emitter, dispatch_reg, table);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!(                                   // load the class-specific instance-vtable pointer
                "ldr {}, [{}, {}, lsl #3]",
                dispatch_reg, dispatch_reg, class_id_reg
            ));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!(                                   // load the class-specific instance-vtable pointer
                "mov {}, QWORD PTR [{} + {} * 8]",
                dispatch_reg, dispatch_reg, class_id_reg
            ));
        }
    }
    abi::emit_load_from_address(ctx.emitter, dispatch_reg, dispatch_reg, slot * 8);
    super::reference_return_dispatch::emit_call(ctx, dispatch_reg, &reference_entries, &target.return_ty)
}

/// Publishes the line of a call INTO a synthesized builtin class, for the exceptions it raises.
///
/// php reports the CALL SITE for an exception an internal method throws, because the `new` lives
/// in php-src and has no php line of its own. The synthesized bodies here are in exactly that
/// position: their `new` carries no span, so `getLine()` answered 0 and the uncaught report
/// dropped both its ` in FILE:LINE` suffix and its `thrown in` tail — MEASURED against
/// `(new SplFileInfo("nope"))->getSize()`, which php reports at the line of the call.
///
/// Only calls into a class the PROGRAM DID NOT DECLARE publish anything, so an ordinary method
/// call costs nothing. The predicate is the declaration's own span: a compiler-injected class
/// carries `Span::dummy()`. Reading whether the emitted BODIES were synthetic answered the same
/// question for the classes built from a synthesized AST and the wrong one for the rest —
/// `SplFixedArray` has no PHP body at all, its `new` and its throws are runtime helpers, and it
/// reported `line=0` where php reports the line of the `new`.
///
/// NOT the primary scratch: `emit_store_reg_to_symbol` resolves the symbol's own address through
/// it, which would overwrite the value before the store.
pub(super) fn publish_internal_call_line(
    ctx: &mut FunctionContext<'_>,
    inst: &crate::ir::Instruction,
    class_name: &str,
) {
    let Some(span) = inst.span else {
        return;
    };
    if span.line == 0 || !class_is_compiler_injected(ctx, class_name) {
        return;
    }
    publish_internal_call_trace_frame(ctx, inst, class_name);
    let reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, reg, i64::from(span.line));
    abi::emit_store_reg_to_symbol(ctx.emitter, reg, "_rt_internal_call_line", 0);
    // The same line, in the form a WARNING wants. `publish_diagnostic_location` only fires for an
    // instruction whose effects admit `MAY_WARN`, and a call into one of these classes may not:
    // the refinement pass unions the summaries of every class the receiver could hold and drops
    // the whole answer when one of them has none, leaving the lowering's own effects — which do
    // not mention warnings. MEASURED, `(new ArrayIterator([1]))->offsetGet(7)` raised
    // `Undefined array key 7` with NO ` in FILE on line N` at all, while the `ArrayObject`
    // spelling of the same call, whose summary did resolve, named its line correctly.
    crate::codegen::lower_inst::publish_diagnostic_line(ctx, span.line);
}

/// Records php's frame for this call, and publishes whether the chain it belongs to is COMPLETE.
///
/// An exception raised inside a builtin class is reported with the CALL as its frame `#0` —
/// `#0 p.php(13): SplFileInfo->getSize()` — and the arguments are the ones passed HERE, not the
/// synthesized body's own parameters, so the frame has to be recorded at the call.
///
/// `main` is the one caller this lowering can prove nothing hides. Anywhere else the chain would
/// need the enclosing function's frame and its callers, so the site publishes zero and the report
/// stays silent rather than printing a trace that is short — `#0 {main}` where php names a
/// function is a wrong answer, not a missing one.
///
/// The recording is skipped entirely off `main`, which is also what keeps it off hot paths: a
/// method called in a loop inside a user function pays two stores, not a frame render.
fn publish_internal_call_trace_frame(
    ctx: &mut FunctionContext<'_>,
    inst: &crate::ir::Instruction,
    class_name: &str,
) {
    let reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, reg, i64::from(ctx.is_main));
    abi::emit_store_reg_to_symbol(ctx.emitter, reg, "_rt_trace_site_exact", 0);
    if !ctx.is_main {
        return;
    }
    let Some((frame_name, arguments)) = internal_call_frame_shape(ctx, inst, class_name) else {
        return;
    };
    super::exceptions::emit_builtin_class_call_trace_frame(ctx, inst, &frame_name, &arguments);
}

/// Names the frame php would print for this call, and the operands it renders as its arguments.
///
/// A `new` is php's `Class->__construct(…)` — measured, `new DirectoryIterator("dtest")` reports
/// `DirectoryIterator->__construct('dtest')`. An instance call is `Class->method(…)`, and its
/// first operand is the RECEIVER rather than an argument.
fn internal_call_frame_shape(
    ctx: &FunctionContext<'_>,
    inst: &crate::ir::Instruction,
    class_name: &str,
) -> Option<(String, Vec<crate::ir::ValueId>)> {
    match inst.op {
        crate::ir::Op::ObjectNew => Some((
            format!("{class_name}->__construct"),
            inst.operands.clone(),
        )),
        crate::ir::Op::MethodCall | crate::ir::Op::NullsafeMethodCall => {
            let method = method_name_data(ctx, inst).ok()?;
            // ASKING an exception about itself is not a frame in anyone's trace. The buffer holds
            // one trace at a time, so recording here replaced the frames `getTraceAsString()` was
            // being asked to render with a frame for the question — and left them replaced for
            // whatever was reported next.
            if super::throwable_methods::is_throwable_standard_method_key(&php_symbol_key(method)) {
                return None;
            }
            Some((
                format!("{}->{method}", frame_class_for_method(ctx, class_name, method)),
                inst.operands.iter().skip(1).copied().collect(),
            ))
        }
        _ => None,
    }
}

/// Names the class php puts in a trace frame: the one that DECLARES the method.
///
/// php prints the declaring class, not the receiver's. MEASURED on `php -n` 8.5.6 with a plain
/// user hierarchy — `(new Derived())->boom()` reports `#0 …: Base->boom()` — and the SPL surface
/// is the same rule: `(new SplTempFileObject())->getSize()` reports `SplFileInfo->getSize()`,
/// because `getSize()` is declared there and neither `SplFileObject` nor `SplTempFileObject`
/// overrides it. elephc named the RECEIVER, which is right only when the two coincide.
///
/// `method_declaring_classes` is the checker's own answer and already accounts for overrides;
/// falling back to the receiver keeps a class with no schema entry naming something rather than
/// nothing.
fn frame_class_for_method(ctx: &FunctionContext<'_>, class_name: &str, method: &str) -> String {
    ctx.module
        .class_infos
        .get(class_name)
        .and_then(|class| class.method_declaring_classes.get(&php_symbol_key(method)))
        .cloned()
        .unwrap_or_else(|| class_name.to_string())
}

/// Reports whether this class came from the compiler rather than from the program's source.
fn class_is_compiler_injected(ctx: &FunctionContext<'_>, class_name: &str) -> bool {
    ctx.module
        .class_infos
        .get(class_name)
        .is_some_and(|class_info| class_info.declaration_span.line == 0)
}

/// Calls a resolved target through the ABI selected from its caller-visible signature.
pub(super) fn emit_resolved_method_call(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
) -> Result<()> {
    if let Some(slot) = target.dynamic_slot {
        return emit_dynamic_instance_method_call_with_abi(ctx, slot, target);
    }
    emit_direct_resolved_method_call(ctx, target)
}

/// Calls one statically selected implementation through its validated ABI entry.
pub(super) fn emit_direct_resolved_method_call(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
) -> Result<()> {
    let symbol = if target.source_abi {
        let class_info = ctx.module.class_infos.get(&target.impl_class).ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "source method ABI target on unknown class {}",
                target.impl_class
            ))
        })?;
        let physical = class_info.methods.get(&target.method_key).ok_or_else(|| {
            CodegenIrError::unsupported(format!(
                "source method ABI target missing {}::{}",
                target.impl_class, target.method_key
            ))
        })?;
        if crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(physical) {
            crate::codegen_support::source_method_adapters::source_method_entry_symbol(
                &target.impl_class,
                &target.method_key,
                physical,
                crate::codegen_support::source_method_adapters::MethodKind::Instance,
            )
            .map_err(CodegenIrError::unsupported)?
        } else {
            method_symbol(&target.impl_class, &target.method_key)
        }
    } else {
        method_symbol(&target.impl_class, &target.method_key)
    };
    abi::emit_call_label(ctx.emitter, &symbol);
    Ok(())
}

/// Validates an instance method's declared parameters before argument coercion.
pub(super) fn emit_method_literal_parameter_guards(
    ctx: &mut FunctionContext<'_>,
    target: &MethodCallTarget,
    operands: &[ValueId],
) -> Result<()> {
    let signature = ctx.module.class_infos.get(&target.impl_class)
        .and_then(|class| class.methods.get(&target.method_key))
        .ok_or_else(|| CodegenIrError::unsupported(format!(
            "missing declared method signature {}::{}", target.impl_class, target.method_key,
        )))?;
    let parameters = if target.source_abi
        && crate::codegen_support::source_method_adapters::uses_physical_func_args_abi(signature)
    {
        crate::codegen_support::source_method_adapters::source_visible_signature(signature)
            .map_err(CodegenIrError::unsupported)?.params
    } else {
        signature.params.clone()
    };
    super::direct_calls::emit_literal_declared_parameter_guards(
        ctx, operands, &parameters, &format!("{}::{}", target.impl_class, target.method_key),
    )
}

/// Returns true when the current EIR module includes the target class method body.
pub(super) fn class_method_already_emitted(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    method_key: &str,
    is_static: bool,
) -> bool {
    ctx.shared.module_callable_index(ctx.module)
        .has_emitted_method(class_name, method_key, is_static)
}

/// Stores a call result, boxing concrete returns for generic EIR result slots.
pub(super) fn store_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    return_ty: &PhpType,
) -> Result<()> {
    if let Some(result) = inst.result {
        let result_ty = ctx.value_php_type(result)?;
        // A `?ptr<T>` result boxes by its declared type, so address 0 is PHP null.
        let box_ty = crate::types::mixed_box_php_type(return_ty);
        let return_ty = return_ty.codegen_repr();
        if return_ty == PhpType::Void || result_ty == PhpType::Void {
            abi::emit_load_int_immediate(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                0x7fff_ffff_ffff_fffe,
            );
            if matches!(result_ty, PhpType::Mixed | PhpType::Union(_)) {
                emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
            }
            ctx.store_result_value(result)?;
            return Ok(());
        }
        if matches!(result_ty, PhpType::Mixed | PhpType::Union(_)) && return_ty != PhpType::Mixed {
            emit_box_call_result_as_mixed(ctx.emitter, &box_ty);
        }
        ctx.store_result_value(result)?;
    }
    Ok(())
}

/// Boxes a compiled PHP return while retiring only the owner its callee transfers.
///
/// Runtime intrinsics do not publish the private PHP marker and keep using
/// `store_call_result`. Consume the marker before boxing calls can clobber it.
pub(super) fn store_compiled_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    return_ty: &PhpType,
    by_ref_return: bool,
) -> Result<()> {
    if by_ref_return {
        if let Some(result) = inst.result {
            if ctx.call_result_transfers_reference(result) {
                // EIR retains the PHP payload type here, then AdoptRefCellPtr consumes this word.
                ctx.store_int_result_value(result)?;
            } else {
                // Erased dispatch can discover a reference-returning implementation only now.
                // Its caller requested a value, so retire the cell after acquiring a snapshot.
                let result_ty = ctx.value_php_type(result)?;
                super::reference_return_dispatch::emit_value_snapshot(ctx, return_ty, &result_ty)?;
                ctx.store_result_value(result)?;
            }
        } else {
            crate::codegen::runtime_callable_invoker::reference_return::emit_boxed_reference_return(
                ctx.emitter, return_ty,
            );
            abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        }
        return Ok(());
    }
    let Some(result) = inst.result else { return Ok(()); };
    let result_ty = ctx.value_php_type(result)?;
    let representation = return_ty.codegen_repr();
    if (representation == PhpType::Mixed
        || !matches!(result_ty, PhpType::Mixed | PhpType::Union(_)))
        && result_ty.codegen_repr() == representation
        && (representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable))
    {
        // Method-call temporaries own their result even when no ABI boxing is
        // needed. A borrowed static-property return must survive later writes.
        let owned = ctx.next_label("compiled_return_already_owned");
        crate::codegen_support::abi::emit_branch_if_php_return_owned(ctx.emitter, &owned);
        if representation == PhpType::Str {
            abi::emit_call_label(ctx.emitter, "__rt_str_persist");
        } else {
            abi::emit_incref_if_refcounted(ctx.emitter, &representation);
        }
        ctx.emitter.label(&owned);
        return ctx.store_result_value(result);
    }
    if !matches!(result_ty, PhpType::Mixed | PhpType::Union(_))
        || representation == PhpType::Mixed
        || !(representation.is_refcounted() || matches!(representation, PhpType::Str | PhpType::Callable))
    {
        return store_call_result(ctx, inst, return_ty);
    }
    let owned = ctx.next_label("compiled_return_box_owned");
    let done = ctx.next_label("compiled_return_box_done");
    let box_ty = crate::types::mixed_box_php_type(return_ty);
    crate::codegen_support::emit_box_current_php_return_as_mixed(
        ctx.emitter, &box_ty, &owned, &done,
    );
    ctx.store_result_value(result)
}

/// Boxes a call's concrete result for a generic EIR slot.
///
/// The callee hands its caller an owned reference to a heap result, so the box takes that
/// reference over rather than retaining a second one: a method a narrowed receiver's
/// static type does not declare (`if ($shape instanceof Square) { $shape->grow() }`)
/// dispatches through a `Mixed` slot, and the retained copy kept the returned object
/// alive after the box was released, so it was never destructed. Strings keep the
/// copying box, since a returned string may be persistent data the box must not own.
fn emit_box_call_result_as_mixed(emitter: &mut Emitter, return_ty: &PhpType) {
    if matches!(
        return_ty,
        PhpType::Object(_) | PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Callable
    ) {
        emit_box_current_owned_value_as_mixed(emitter, return_ty);
    } else {
        emit_box_current_value_as_mixed(emitter, return_ty);
    }
}

/// Stores a resolved method call's result, honoring by-reference returns.
///
/// A by-reference-returning method hands back a single-word reference-cell pointer in the
/// integer result register (the method body's `Terminator::Return` placed it there), so the
/// result is stored single-word rather than split by the declared `Str`/`Float` return type.
pub(super) fn store_method_call_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: &MethodCallTarget,
) -> Result<()> {
    store_compiled_call_result(ctx, inst, &target.return_ty, target.by_ref_return)
}

/// Resolves an instruction data immediate as a method name.
pub(super) fn method_name_data<'a>(ctx: &'a FunctionContext<'_>, inst: &Instruction) -> Result<&'a str> {
    let data = expect_data(inst)?;
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))
}

