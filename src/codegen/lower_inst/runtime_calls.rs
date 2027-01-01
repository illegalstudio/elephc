//! Purpose:
//! Lowers typed EIR runtime operations after target selection and value placement.
//! Owns concrete helper symbols and physical calling-convention materialization.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_runtime_call()` for typed `RuntimeCall` immediates.
//!
//! Key details:
//! - PHP builtin names never participate in dispatch.
//! - Every typed call validates its EIR signature before emitting a helper call.

use crate::codegen_support::platform::Arch;
use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Instruction, RuntimeCallTarget, UnaryStringRuntime};
use crate::types::PhpType;

use super::receiver_place::ReceiverPlace;
use super::{expect_operand, store_if_result};

/// Lowers one typed runtime operation through its target-specific helper ABI.
pub(super) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeCallTarget,
) -> Result<()> {
    match target {
        RuntimeCallTarget::ReferenceCellMutationLayout =>
            super::reference_payloads::lower_mutation_layout(ctx, inst),
        RuntimeCallTarget::ReferencePropertyCoerce { class_id, slot, is_static } => {
            super::objects::lower_reference_property_coercion(ctx, inst, class_id, slot, is_static)
        }
        RuntimeCallTarget::CallableParameterIsByRef =>
            super::builtins::eval::lower_callable_parameter_is_by_ref(ctx, inst),
        RuntimeCallTarget::NativeCallableParameterIsByRef => {
            let callback = expect_operand(inst, 0)?;
            let name = expect_operand(inst, 1)?;
            let position = expect_operand(inst, 2)?;
            let target = ctx.emitter.target;
            let name_pointer = abi::int_arg_reg_name(target, 1);
            let name_length = abi::int_arg_reg_name(target, 2);
            ctx.load_value_to_reg(position, abi::int_arg_reg_name(target, 3))?;
            ctx.load_string_value_to_regs(name, name_pointer, name_length)?;
            ctx.load_value_to_reg(callback, abi::int_arg_reg_name(target, 0))?;
            abi::emit_call_label(ctx.emitter, "__rt_callable_param_by_ref");
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::SplStorageHasAttachedWriteFetch => super::spl_storage_write_fetch::lower(ctx, inst),
        RuntimeCallTarget::PhpextObjectRelease => {
            ctx.load_value_to_result(expect_operand(inst, 0)?)?;
            abi::emit_call_label(ctx.emitter, "__rt_decref_object");
            Ok(())
        }
        RuntimeCallTarget::PhpextPublishObjectRoots => {
            abi::emit_call_label(ctx.emitter, "__rt_gc_phpext_roots");
            Ok(())
        }
        RuntimeCallTarget::PhpextCollectObjectCycles => {
            abi::emit_call_label(ctx.emitter, "__rt_gc_collect_cycles_explicit");
            Ok(())
        }
        RuntimeCallTarget::WeakObjectId => {
            let receiver = expect_operand(inst, 0)?;
            ctx.load_value_to_result(receiver)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
            let result = abi::int_result_reg(ctx.emitter);
            let payload = if ctx.emitter.target.arch == crate::codegen::platform::Arch::AArch64 { "x1" } else { "rdi" };
            abi::emit_reg_move(ctx.emitter, result, payload);
            abi::emit_call_label(ctx.emitter, "__rt_object_handle_of");
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::WeakReferenceCreate | RuntimeCallTarget::WeakReferenceGet => {
            let receiver = expect_operand(inst, 0)?;
            ctx.load_value_to_result(receiver)?;
            abi::emit_call_label(ctx.emitter, if target == RuntimeCallTarget::WeakReferenceCreate {
                "__rt_weak_reference_create"
            } else { "__rt_weak_reference_get" });
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::DirectoryRead
        | RuntimeCallTarget::DirectoryRewind
        | RuntimeCallTarget::DirectoryClose => {
            super::builtins::io::lower_directory_method(ctx, inst, target)
        }
        RuntimeCallTarget::DirectoryClassName => super::objects::lower_directory_class_name(ctx, inst),
        RuntimeCallTarget::DirectoryRefuseNew => super::objects::lower_directory_refuse_new(ctx, inst),
        RuntimeCallTarget::ExecutablePath => {
            abi::emit_call_label(ctx.emitter, "__rt_php_binary");
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::ThrowableInitialize => lower_throwable_initialize(ctx, inst),
        RuntimeCallTarget::ThrowableToString => {
            ctx.load_value_to_result(expect_operand(inst, 0)?)?;
            abi::emit_call_label(ctx.emitter, "__rt_throwable_to_string");
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::ExceptionChain => lower_exception_chain(ctx, inst),
        RuntimeCallTarget::ExceptionFinallyChain => lower_exception_finally_chain(ctx, inst),
        RuntimeCallTarget::ExceptionDiscard => lower_exception_discard(ctx, inst),
        RuntimeCallTarget::ExceptionCatchHostReplacement => {
            lower_exception_catch_host_replacement(ctx, inst)
        }
        RuntimeCallTarget::PropertyHashRead => {
            super::objects::lower_property_hash_read(ctx, inst)
        }
        RuntimeCallTarget::PropertyHashContains => {
            super::objects::lower_property_hash_contains(ctx, inst)
        }
        RuntimeCallTarget::PropertyHashFetchForWrite => {
            super::objects::lower_property_hash_fetch_for_write(ctx, inst)
        }
        RuntimeCallTarget::ArrayFetchForWrite
        | RuntimeCallTarget::ArrayFetchForWriteAlreadyDiagnosed => {
            super::lower_array_fetch_for_write_runtime_call(ctx, inst, false)
        }
        RuntimeCallTarget::PendingAppendFetchForWrite
        | RuntimeCallTarget::PendingAppendFetchForWriteAlreadyDiagnosed => {
            super::lower_array_fetch_for_write_runtime_call(ctx, inst, true)
        }
        RuntimeCallTarget::AutoVivifyArray => lower_auto_vivify_array(ctx, inst, false),
        RuntimeCallTarget::AutoVivifyHash => lower_auto_vivify_array(ctx, inst, true),
        RuntimeCallTarget::HashEntryBindReference => lower_hash_entry_bind_reference(ctx, inst),
        RuntimeCallTarget::StdClassAdoptReferences => lower_stdclass_adopt_references(ctx, inst),
        RuntimeCallTarget::EvalGlobalRefresh => {
            lower_eval_global_sync(ctx, inst, "__elephc_eval_global_refresh")
        }
        RuntimeCallTarget::EvalGlobalPublish => {
            lower_eval_global_sync(ctx, inst, "__elephc_eval_global_publish")
        }
        RuntimeCallTarget::ReferenceCellShareStorage => lower_reference_cell_share_storage(ctx, inst),
        RuntimeCallTarget::HashEntrySetReference => {
            super::hashes::lower_hash_reference_set(ctx, inst)
        }
        RuntimeCallTarget::StringWriteOffset => super::string_write_offsets::lower_offset(ctx, inst),
        RuntimeCallTarget::WriteDiagnostic => super::string_write_offsets::lower_diagnostic(ctx, inst),
        RuntimeCallTarget::MixedArrayCellHasLiveOwner => super::runtime_array_liveness::lower(ctx, inst),
        RuntimeCallTarget::MixedCellHasOtherOwner
        | RuntimeCallTarget::ObjectCellHasOtherOwner => lower_heap_cell_has_other_owner(ctx, inst),
        RuntimeCallTarget::MixedCellPromoteToHash(sort) => {
            lower_mixed_cell_promote_to_hash(ctx, inst, sort, false)
        }
        RuntimeCallTarget::MixedCellPromoteAttachedToHash(sort) => {
            lower_mixed_cell_promote_to_hash(ctx, inst, sort, true)
        }
        RuntimeCallTarget::MixedCellClone => lower_mixed_cell_clone(ctx, inst),
        RuntimeCallTarget::MixedBitNot => {
            let value = expect_operand(inst, 0)?;
            ctx.load_value_to_result(value)?;
            abi::emit_call_label(ctx.emitter, "__rt_mixed_bit_not");
            store_if_result(ctx, inst)
        }
        RuntimeCallTarget::MixedCellResolveForWrite => lower_mixed_cell_resolve_for_write(ctx, inst),
        RuntimeCallTarget::MixedCellCopyForWrite => lower_mixed_cell_copy_for_write(ctx, inst),
        RuntimeCallTarget::ArrayUnpackToHash => lower_array_unpack_to_hash(ctx, inst),
        RuntimeCallTarget::ExceptionGuardOwned => super::exception_instructions::lower_guard_owned(ctx, inst),
        RuntimeCallTarget::ExceptionUnguardOwned => super::exception_instructions::lower_unguard_owned(ctx, inst),
        RuntimeCallTarget::ExceptionUpdateArrayGuard | RuntimeCallTarget::ExceptionUpdateHashGuard =>
            super::exception_instructions::lower_update_array_guard(ctx, inst),
        RuntimeCallTarget::CallArgumentValidateUnpack
        | RuntimeCallTarget::CallArgumentCollectPositionals
        | RuntimeCallTarget::CallArgumentCollectNamed => super::call_argument_unpack::lower(ctx, inst, target),
        RuntimeCallTarget::UnaryString(runtime) => lower_unary_string(ctx, inst, runtime),
        RuntimeCallTarget::StringOffsetSet => lower_string_offset_set(ctx, inst),
        RuntimeCallTarget::Pcntl(target) => {
            crate::codegen::lower_inst::builtins::pcntl::lower(ctx, inst, target)
        }
        RuntimeCallTarget::PositionalImplode => {
            super::builtins::strings::lower_implode(ctx, inst, "implode")
        }
        RuntimeCallTarget::Function(target) => super::runtime_functions::lower(ctx, inst, target),
        RuntimeCallTarget::ProfiledFunction { target, .. } => {
            super::runtime_functions::lower(ctx, inst, target)
        }
    }
}

/// Notifies the PHP adapter before performing ordinary native exception chaining.
fn lower_exception_finally_chain(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.len() != 2 {
        return Err(CodegenIrError::invalid_module(
            "finally exception chaining requires two operands",
        ));
    }
    if ctx.emitter.phpext_output {
        let replacement = expect_operand(inst, 0)?;
        let pending = expect_operand(inst, 1)?;
        let result = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_result(pending)?;
        abi::emit_push_reg(ctx.emitter, result);
        ctx.load_value_to_result(replacement)?;
        abi::emit_push_reg(ctx.emitter, result);
        let replacement_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        let pending_arg = abi::int_arg_reg_name(ctx.emitter.target, 1);
        abi::emit_load_temporary_stack_slot(ctx.emitter, replacement_arg, 0);
        abi::emit_load_temporary_stack_slot(ctx.emitter, pending_arg, 16);
        ctx.emitter.bl_c("elephc_php_finally_chain");
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        let pending_visit = ctx.next_label("finally_chain_pending_visit");
        let pending_done = ctx.next_label("finally_chain_pending_done");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &pending_done);
        ctx.emitter.label(&pending_visit);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_reg_move(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            result,
        );
        ctx.emitter.bl_c("elephc_php_finally_chain_pending");
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &pending_visit);
        ctx.emitter.label(&pending_done);
        let replacement_visit = ctx.next_label("finally_chain_replacement_visit");
        let replacement_done = ctx.next_label("finally_chain_replacement_done");
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &replacement_done);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, 0);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &replacement_done);
        ctx.emitter.label(&replacement_visit);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_reg_move(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            result,
        );
        ctx.emitter
            .bl_c("elephc_php_finally_chain_replacement");
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &replacement_visit);
        ctx.emitter.label(&replacement_done);
        abi::emit_release_temporary_stack(ctx.emitter, 32);
    }
    lower_exception_chain(ctx, inst)
}

/// Tells the PHP adapter when a native `finally` jump discarded a host escape or replacement.
fn lower_exception_discard(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(
            "exception discard notification requires one operand",
        ));
    }
    if ctx.emitter.phpext_output {
        let discarded = expect_operand(inst, 0)?;
        let result = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_result(discarded)?;
        abi::emit_push_reg(ctx.emitter, result);
        ctx.emitter.bl_c("elephc_php_discard_exception_begin");
        abi::emit_pop_reg(ctx.emitter, result);
        let visit = ctx.next_label("discard_host_replacement_visit");
        ctx.emitter.label(&visit);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_reg_move(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            result,
        );
        ctx.emitter.bl_c("elephc_php_discard_exception");
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &visit);
    }
    Ok(())
}

/// Tells the PHP adapter when a caught native chain contains a replacement exception.
fn lower_exception_catch_host_replacement(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(
            "caught host replacement notification requires one operand",
        ));
    }
    if ctx.emitter.phpext_output {
        let caught = expect_operand(inst, 0)?;
        let result = abi::int_result_reg(ctx.emitter);
        ctx.load_value_to_result(caught)?;
        let visit = ctx.next_label("catch_host_replacement_visit");
        ctx.emitter.label(&visit);
        abi::emit_push_reg(ctx.emitter, result);
        abi::emit_reg_move(
            ctx.emitter,
            abi::int_arg_reg_name(ctx.emitter.target, 0),
            result,
        );
        ctx.emitter.bl_c("elephc_php_catch_host_replacement");
        abi::emit_pop_reg(ctx.emitter, result);
        abi::emit_call_label(ctx.emitter, "__rt_throwable_previous");
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, &visit);
    }
    Ok(())
}

/// Checks a uniform heap-cell header without adding an owner that would change the answer.
fn lower_heap_cell_has_other_owner(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let done = ctx.next_label("mixed_cell_other_owner_done");
    // -- distinguish attached cell ownership from the sole pending write pin --
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {done}"));                // an absent cell cannot have another owner
            ctx.emitter.instruction("ldr w9, [x0, #-12]");                      // read the uniform heap reference count
            ctx.emitter.instruction("cmp w9, #1");                              // the pending write owns one retained cell reference
            ctx.emitter.instruction("cset x0, hi");                             // another owner keeps the selected parent attached
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // an absent cell cannot have another owner
            ctx.emitter.instruction(&format!("jz {done}"));                     // retain the zero result for an absent cell
            ctx.emitter.instruction("cmp DWORD PTR [rax - 12], 1");             // compare the uniform heap reference count with the pending pin
            ctx.emitter.instruction("seta al");                                 // another owner keeps the selected parent attached
            ctx.emitter.instruction("movzx eax, al");                           // materialize the complete PHP boolean result
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Promotes an independent cell copy and transfers one hash owner to a literal unpack operation.
fn lower_array_unpack_to_hash(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let source = expect_operand(inst, 0)?;
    ctx.load_value_to_result(source)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cell_promote_to_hash");
    // The promotion lends its payload. Acquire a result owner before retiring the clone,
    // including the invalid-value path where the returned null pointer needs no retain.
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    let valid = ctx.next_label("array_unpack_hash_valid");
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &valid);
    super::exceptions::emit_error(ctx, "Only arrays and Traversables can be unpacked");
    ctx.emitter.label(&valid);
    store_if_result(ctx, inst)
}

/// Appends the pending exception (operand 1, consumed) to the new one's chain (operand 0).
///
/// `__rt_exception_chain` takes the new exception in the integer result register and the owned
/// pending one beside it — `x0`/`x1` on AArch64, `rax`/`rdi` on x86_64 — which is not the
/// ordinary argument order on x86_64, so the pair is staged by hand.
fn lower_exception_chain(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 2 {
        return Err(CodegenIrError::invalid_module("exception chaining requires two operands"));
    }
    let new = expect_operand(inst, 0)?;
    let pending = expect_operand(inst, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(pending)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_result(new)?;
    let pending_reg = match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => "x1",
        crate::codegen::platform::Arch::X86_64 => "rdi",
    };
    abi::emit_pop_reg(ctx.emitter, pending_reg);
    abi::emit_call_label(ctx.emitter, "__rt_exception_chain");
    Ok(())
}

/// Retains actual boxed caller storage without overwriting its reference marker.
fn lower_mixed_cell_resolve_for_write(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let cell = expect_operand(inst, 0)?;
    ctx.load_value_to_result(cell)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_deref");
    let retain = ctx.next_label("nested_ref_retain");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {retain}"));              // preserve missing-cell behavior
            ctx.emitter.instruction("ldr x9, [x0]");                            // inspect the stored Mixed tag
            ctx.emitter.instruction("cmp x9, #11");                             // caller-reference markers carry indirect storage
            ctx.emitter.instruction(&format!("b.ne {retain}"));                 // retain ordinary cells directly
            ctx.emitter.instruction("ldr x9, [x0, #16]");                       // load the caller storage representation
            ctx.emitter.instruction("cmp x9, #7");                              // boxed reference arguments use Mixed slots
            ctx.emitter.instruction(&format!("b.ne {retain}"));                 // leave concrete markers to their existing adapters
            ctx.emitter.instruction("ldr x0, [x0, #8]");                        // load the caller slot address
            ctx.emitter.instruction("ldr x0, [x0]");                            // borrow the caller's actual Mixed cell
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // preserve missing-cell behavior
            ctx.emitter.instruction(&format!("jz {retain}"));                   // skip marker reads on a missing cell
            ctx.emitter.instruction("cmp QWORD PTR [rax], 11");                 // caller-reference markers carry indirect storage
            ctx.emitter.instruction(&format!("jne {retain}"));                  // retain ordinary cells directly
            ctx.emitter.instruction("cmp QWORD PTR [rax + 16], 7");             // boxed reference arguments use Mixed slots
            ctx.emitter.instruction(&format!("jne {retain}"));                  // leave concrete markers to their existing adapters
            ctx.emitter.instruction("mov rax, QWORD PTR [rax + 8]");            // load the caller slot address
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // borrow the caller's actual Mixed cell
        }
    }
    ctx.emitter.label(&retain);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_deref");
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    store_if_result(ctx, inst)
}

/// Detaches an ordinary public getter value while keeping explicit references writable.
fn lower_mixed_cell_copy_for_write(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let cell = expect_operand(inst, 0)?;
    let actual = ctx.load_value_to_result(cell)?.codegen_repr();
    if actual != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime array.mixed_cell_copy_for_write expected Mixed, got {:?}",
            actual,
        )));
    }
    let retain = ctx.next_label("public_write_reference_retain");
    let clone = ctx.next_label("public_write_value_clone");
    let done = ctx.next_label("public_write_copy_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {done}"));                // preserve an absent public getter result
            ctx.emitter.instruction("ldr x9, [x0]");                            // inspect direct and persistent reference markers
            ctx.emitter.instruction("cmp x9, #11");                             // direct caller-reference markers stay attached
            ctx.emitter.instruction(&format!("b.eq {retain}"));                 // retain the marker instead of detaching its value
            ctx.emitter.instruction("cmp x9, #7");                              // nested Mixed may be an explicit PHP reference
            ctx.emitter.instruction(&format!("b.ne {clone}"));                  // ordinary values receive independent Mixed storage
            ctx.emitter.instruction("ldr x9, [x0, #16]");                       // inspect the persistent-reference flag
            ctx.emitter.instruction("cmp x9, #1");                              // flag one denotes shared writable reference identity
            ctx.emitter.instruction(&format!("b.eq {retain}"));                 // preserve that identity through the later write resolver
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // preserve an absent public getter result
            ctx.emitter.instruction(&format!("jz {done}"));                     // avoid reading a missing cell
            ctx.emitter.instruction("cmp QWORD PTR [rax], 11");                 // direct caller-reference markers stay attached
            ctx.emitter.instruction(&format!("je {retain}"));                   // retain the marker instead of detaching its value
            ctx.emitter.instruction("cmp QWORD PTR [rax], 7");                  // nested Mixed may be an explicit PHP reference
            ctx.emitter.instruction(&format!("jne {clone}"));                   // ordinary values receive independent Mixed storage
            ctx.emitter.instruction("cmp QWORD PTR [rax + 16], 1");             // flag one denotes shared writable reference identity
            ctx.emitter.instruction(&format!("je {retain}"));                   // preserve that identity through the later write resolver
        }
    }
    ctx.emitter.label(&clone);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    ctx.emit_branch(&done);
    ctx.emitter.label(&retain);
    abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Materializes normalized constructor parameters through the shared target-aware call ABI.
fn lower_throwable_initialize(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 4 {
        return Err(CodegenIrError::invalid_module("Throwable initialization requires four operands"));
    }
    let types = [PhpType::Object("Throwable".into()), PhpType::Str, PhpType::Int, PhpType::Mixed];
    let overflow = super::materialize_direct_call_args(ctx, &inst.operands, &types)?;
    let padding = super::direct_call_stack_pad_bytes(ctx, overflow);
    abi::emit_reserve_temporary_stack(ctx.emitter, padding);
    abi::emit_call_label(ctx.emitter, "__rt_throwable_initialize");
    abi::emit_release_temporary_stack(ctx.emitter, padding + overflow);
    Ok(())
}

/// Clones a stored Mixed cell before a nested mutation publishes a new payload.
///
/// A shallow COW clone of an array or hash keeps its boxed Mixed slots shared. This operation
/// preserves scalar tags exactly and delegates tag-4/tag-5 payload retention to
/// `__rt_mixed_from_value`, so the returned cell may be safely promoted and installed only in the
/// mutating parent. A null cell remains null for the caller's existing TypeError guard.
fn lower_mixed_cell_clone(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime array.mixed_cell_clone expected 1 operand, got {}",
            inst.operands.len(),
        )));
    }
    let cell = expect_operand(inst, 0)?;
    let actual = ctx.load_value_to_result(cell)?.codegen_repr();
    if actual != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime array.mixed_cell_clone expected Mixed, got {:?}",
            actual,
        )));
    }
    let done = ctx.next_label("mixed_cell_clone_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", done));              // absent cells stay absent so the following promotion raises the normal TypeError
            ctx.emitter.instruction("ldr x2, [x0, #16]");                       // load the copied Mixed high payload before reusing x0 for the tag
            ctx.emitter.instruction("ldr x1, [x0, #8]");                        // load the copied Mixed low payload for the retaining box helper
            ctx.emitter.instruction("ldr x0, [x0]");                            // pass the original runtime tag to the retaining box helper
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // absent cells stay absent so the following promotion raises the normal TypeError
            ctx.emitter.instruction(&format!("jz {}", done));                   // bypass payload loads when no boxed cell was stored
            ctx.emitter.instruction("mov rsi, QWORD PTR [rax + 16]");           // load the copied Mixed high payload before reusing rax for the tag
            ctx.emitter.instruction("mov rdi, QWORD PTR [rax + 8]");            // load the copied Mixed low payload for the retaining box helper
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // pass the original runtime tag to the retaining box helper
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Promotes or borrows the array payload of a boxed Mixed cell for a nested key sort.
///
/// The helper mutates tag-4 cells in place, borrows tag-5 payloads unchanged, and returns zero
/// for a null/scalar/missing cell. Its valid hash result remains borrowed from the cell, so EIR
/// ownership stays with the parent storage rather than treating it as freshly owned.
fn lower_mixed_cell_promote_to_hash(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    sort: crate::ir::ArrayKeySort,
    attached: bool,
) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime array.mixed_cell_promote_to_hash expected 1 operand, got {}",
            inst.operands.len(),
        )));
    }
    let cell = expect_operand(inst, 0)?;
    let actual = ctx.load_value_to_result(cell)?.codegen_repr();
    if actual != PhpType::Mixed {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime array.mixed_cell_promote_to_hash expected Mixed, got {:?}",
            actual,
        )));
    }
    if attached {
        separate_shared_attached_cell(ctx, cell)?;
        ctx.load_value_to_result(cell)?;
    }
    if ctx.emitter.target.arch == crate::codegen::platform::Arch::X86_64 {
        ctx.emitter.instruction("mov rdi, rax");                                // pass the boxed Mixed cell in the SysV first-argument register
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_cell_promote_to_hash");
    let valid = ctx.next_label("mixed_cell_promote_to_hash_valid");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbnz x0, {}", valid));            // nonzero helper results are valid borrowed hash payloads
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // distinguish an invalid Mixed receiver from a hash payload
            ctx.emitter.instruction(&format!("jnz {}", valid));                 // nonzero helper results are valid borrowed hash payloads
        }
    }
    super::exceptions::emit_type_error(
        ctx,
        &format!(
            "{}(): Argument #1 ($array) must be of type array, non-array value given",
            sort.php_name()
        ),
    );
    ctx.emitter.label(&valid);
    store_if_result(ctx, inst)
}

/// Copy-on-write separates an attached Mixed cell that another variable still shares.
///
/// The promotion mutates its cell in place: it republishes the unique, key-sorted hash into the
/// cell's payload word. `$copy = $array;` shares the boxed zval itself, so an in-place promotion
/// reordered the copy too — `k($m)` with `function k(array &$a) { ksort($a); }` sorted `$ma` as
/// well. A sole owner keeps mutating in place, so an unshared sort still costs nothing.
///
/// Only a receiver resolvable to a writable slot can be separated; anything else keeps the
/// existing in-place behaviour.
fn separate_shared_attached_cell(ctx: &mut FunctionContext<'_>, cell: crate::ir::ValueId) -> Result<()> {
    let receiver = ReceiverPlace::resolve(ctx, cell)?;
    // A raw local slot publishes without retiring what it held, so this has to release the
    // replaced cell itself; the ref-cell write-back already retires its previous occupant.
    let retires_replaced_cell = match receiver {
        // A global-backed receiver's write-back retires the symbol's previous cell itself.
        ReceiverPlace::RefCell(_) | ReceiverPlace::Global { .. } => true,
        ReceiverPlace::Local(_) => false,
        ReceiverPlace::Opaque | ReceiverPlace::Property { .. } => return Ok(()),
    };
    let done = ctx.next_label("mixed_cell_attached_separate_done");
    ctx.load_value_to_result(cell)?;
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {done}"));                // an absent cell has nothing to separate
            ctx.emitter.instruction("ldr w9, [x0, #-12]");                      // read the cell refcount from the uniform heap header
            ctx.emitter.instruction("cmp w9, #1");                              // is this zval shared with another variable?
            ctx.emitter.instruction(&format!("b.ls {done}"));                   // a sole owner may be promoted in place
            abi::emit_push_reg(ctx.emitter, "x0");                              // keep the replaced cell addressable for its release
            ctx.emitter.instruction("ldr x2, [x0, #16]");                       // copy the shared cell high payload word
            ctx.emitter.instruction("ldr x1, [x0, #8]");                        // copy the shared cell low payload word
            ctx.emitter.instruction("ldr x0, [x0]");                            // copy the shared cell runtime value tag
        }
        crate::codegen::platform::Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // an absent cell has nothing to separate
            ctx.emitter.instruction(&format!("jz {done}"));                     // keep the promotion on its ordinary path
            ctx.emitter.instruction("mov r10d, DWORD PTR [rax - 12]");          // read the cell refcount from the uniform heap header
            ctx.emitter.instruction("cmp r10d, 1");                             // is this zval shared with another variable?
            ctx.emitter.instruction(&format!("jbe {done}"));                    // a sole owner may be promoted in place
            abi::emit_push_reg(ctx.emitter, "rax");                             // keep the replaced cell addressable for its release
            ctx.emitter.instruction("mov rsi, QWORD PTR [rax + 16]");           // copy the shared cell high payload word
            ctx.emitter.instruction("mov rdi, QWORD PTR [rax + 8]");            // copy the shared cell low payload word
            ctx.emitter.instruction("mov rax, QWORD PTR [rax]");                // copy the shared cell runtime value tag
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
    ctx.store_result_value(cell)?;
    receiver.store_back_value(ctx, cell)?;
    if !retires_replaced_cell {
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    } else {
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Lowers a typed `Str -> Str` transform using the internal string result register pair.
fn lower_unary_string(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    runtime: UnaryStringRuntime,
) -> Result<()> {
    if inst.operands.len() != 1 {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime {} expected 1 operand, got {}",
            runtime.as_eir(),
            inst.operands.len(),
        )));
    }
    let value = expect_operand(inst, 0)?;
    let actual = ctx.load_value_to_result(value)?.codegen_repr();
    if actual != PhpType::Str {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime {} expected Str, got {:?}",
            runtime.as_eir(),
            actual,
        )));
    }
    abi::emit_call_label(ctx.emitter, unary_string_symbol(runtime));
    if runtime == UnaryStringRuntime::BinToHex {
        let owned = ctx.next_label("bin2hex_heap_result_owned");
        let ready = ctx.next_label("bin2hex_result_ready");
        let (pointer, length) = abi::string_result_regs(ctx.emitter);
        abi::emit_push_reg_pair(ctx.emitter, pointer, length);
        abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
        let result = abi::int_result_reg(ctx.emitter);
        ctx.emitter.instruction(&format!("cmp {result}, 1"));                   // reserve returns a fresh owned string only after leaving scratch storage
        ctx.emitter.instruction(&format!("{} {owned}", if ctx.emitter.target.arch == crate::codegen::platform::Arch::AArch64 { "b.eq" } else { "je" })); // preserve an already-owned heap result
        abi::emit_pop_reg_pair(ctx.emitter, pointer, length);
        abi::emit_call_label(ctx.emitter, "__rt_str_persist");                 // copy the scratch result before later string operations reuse it
        abi::emit_jump(ctx.emitter, &ready);
        ctx.emitter.label(&owned);
        abi::emit_pop_reg_pair(ctx.emitter, pointer, length);
        ctx.emitter.label(&ready);
    }
    store_if_result(ctx, inst)
}

/// Returns an owned managed cell sharing the PHP reference stored at a boxed Mixed address.
///
/// The operand addresses storage without a heap header, such as a program global's symbol, so
/// that address can never be retained itself. The runtime helper installs a persistent
/// reference wrapper there when it still holds a plain box, and gives the new cell its own
/// share of the wrapper.
fn lower_reference_cell_share_storage(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let address = expect_operand(inst, 0)?;
    ctx.load_value_to_reg(address, abi::int_result_reg(ctx.emitter))?;
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_retain_mixed");
    store_if_result(ctx, inst)
}

/// Rebinds an existing hash entry to a caller-owned managed reference cell.
///
/// Operands: the hash, the key and the live cell. The entry was inserted by the lowering
/// before this call; a miss is a no-op (the value has no reference storage to share).
fn lower_hash_entry_bind_reference(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let hash = expect_operand(inst, 0)?;
    let key = expect_operand(inst, 1)?;
    let cell = expect_operand(inst, 2)?;
    let done = ctx.next_label("hash_entry_bind_reference_done");
    match ctx.emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            super::hashes::materialize_hash_key_aarch64(ctx, key)?;
            ctx.load_value_to_reg(hash, "x0")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
            ctx.emitter.instruction(&format!("cbz x4, {done}"));                // a missing entry has no reference storage to bind
            ctx.emitter.instruction("add x0, x4, #24");                         // address the entry's low value word
            ctx.load_value_to_reg(cell, "x1")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_entry_bind_reference");
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            super::hashes::materialize_hash_key_x86_64(ctx, key)?;
            ctx.load_value_to_reg(hash, "rdi")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_get");
            ctx.emitter.instruction(&format!("test r8, r8"));                   // did the lookup find a matching entry?
            ctx.emitter.instruction(&format!("jz {done}"));                     // a missing entry has no reference storage to bind
            ctx.emitter.instruction("lea rdi, [r8 + 24]");                      // address the entry's low value word
            ctx.load_value_to_reg(cell, "rsi")?;
            abi::emit_call_label(ctx.emitter, "__rt_hash_entry_bind_reference");
        }
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Calls a Magician global bridge with a global's name and symbol address. Programs that never
/// link the interpreter have no running `eval()` to keep in step with.
fn lower_eval_global_sync(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    helper: &str,
) -> Result<()> {
    if !ctx.module.required_runtime_features.eval_bridge {
        return Ok(());
    }
    let name = expect_operand(inst, 0)?;
    let cell = expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    ctx.load_value_to_reg(cell, abi::int_arg_reg_name(target, 2))?;
    ctx.load_string_value_to_regs(
        name,
        abi::int_arg_reg_name(target, 0),
        abi::int_arg_reg_name(target, 1),
    )?;
    let symbol = target.extern_symbol(helper);
    abi::emit_call_label(ctx.emitter, &symbol);
    Ok(())
}

/// Binds the properties of an `(object)` cast to the references its source array holds.
///
/// The first operand is the cast's result and the second its source. Either may be a boxed
/// Mixed cell, in which case anything but a stdClass built from an associative array is left
/// alone; a source that is not a hash cannot hold references at all.
fn lower_stdclass_adopt_references(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let object = expect_operand(inst, 0)?;
    let source = expect_operand(inst, 1)?;
    let target = ctx.emitter.target;
    let result_reg = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("adopt_references_done");
    let source_boxed = matches!(ctx.value_php_type(source)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    let object_boxed = matches!(ctx.value_php_type(object)?.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    ctx.load_value_to_reg(source, result_reg)?;
    if source_boxed {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        branch_unless_tag(ctx, 5, &done);
        let payload = match target.arch {
            Arch::AArch64 => "x1",
            Arch::X86_64 => "rdi",
        };
        abi::emit_reg_move(ctx.emitter, result_reg, payload);
    }
    abi::emit_push_reg(ctx.emitter, result_reg);
    abi::emit_call_label(ctx.emitter, "__rt_heap_kind");
    let no_hash = ctx.next_label("adopt_references_not_a_hash");
    branch_unless_tag(ctx, 3, &no_hash);
    ctx.load_value_to_reg(object, result_reg)?;
    if object_boxed {
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        branch_unless_tag(ctx, 6, &no_hash);
        let payload = match target.arch {
            Arch::AArch64 => "x1",
            Arch::X86_64 => "rdi",
        };
        abi::emit_reg_move(ctx.emitter, result_reg, payload);
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result_reg);
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 1));
    abi::emit_call_label(ctx.emitter, "__rt_stdclass_adopt_references");
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&no_hash);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&done);
    Ok(())
}

/// Branches to `label` when the integer result register does not hold `tag`.
fn branch_unless_tag(ctx: &mut FunctionContext<'_>, tag: i64, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp x0, #{tag}"));                // is this the runtime shape the binding applies to?
            ctx.emitter.instruction(&format!("b.ne {label}"));                  // anything else holds no reference to adopt
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {tag}"));                // is this the runtime shape the binding applies to?
            ctx.emitter.instruction(&format!("jne {label}"));                   // anything else holds no reference to adopt
        }
    }
}

/// Returns the operand pointer unchanged, or allocates an empty indexed array when it is zero.
///
/// The loaded slot is passed unmodified: an unbound local is the zero pointer. The result is
/// published by the caller only after the offset and value expressions have run.
fn lower_auto_vivify_array(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    hash: bool,
) -> Result<()> {
    let loaded = expect_operand(inst, 0)?;
    let result = inst
        .result
        .ok_or_else(|| CodegenIrError::invalid_module("auto-vivified array missing result value"))?;
    let result_ty = ctx.value_php_type(result)?.codegen_repr();
    let (stride, value_tag) = if hash {
        let PhpType::AssocArray { value, .. } = &result_ty else {
            return Err(CodegenIrError::unsupported(format!(
                "auto-vivified hash result PHP type {:?}",
                result_ty
            )));
        };
        (0, crate::codegen::runtime_value_tag(&value.codegen_repr()) as i64)
    } else {
        let PhpType::Array(element) = &result_ty else {
            return Err(CodegenIrError::unsupported(format!(
                "auto-vivified array result PHP type {:?}",
                result_ty
            )));
        };
        (match element.codegen_repr() {
            PhpType::Str => 16,
            PhpType::Void | PhpType::Never => 0,
            _ => 8,
        }, 0)
    };
    let existing = ctx.next_label("array_auto_vivify_existing");
    let done = ctx.next_label("array_auto_vivify_done");
    ctx.load_value_to_result(loaded)?;
    // A binding left by `unset()` or `$a = null` may still carry the in-band null sentinel.
    // It is not a container; treat it like the zero an unbound local loads.
    match ctx.emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                "x9",
                crate::codegen::sentinels::NULL_SENTINEL,
            );
            ctx.emitter.instruction("cmp x0, x9");                              // is the killed slot holding the unset null marker?
            ctx.emitter.instruction("csel x0, xzr, x0, eq");                    // an unset binding starts from an empty container
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            abi::emit_load_int_immediate(
                ctx.emitter,
                "r10",
                crate::codegen::sentinels::NULL_SENTINEL,
            );
            ctx.emitter.instruction("xor r11d, r11d");                          // materialize the empty-container replacement
            ctx.emitter.instruction("cmp rax, r10");                            // is the killed slot holding the unset null marker?
            ctx.emitter.instruction("cmove rax, r11");                          // an unset binding starts from an empty container
        }
    }
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &existing);
    match ctx.emitter.target.arch {
        crate::codegen_support::platform::Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", 0);
            abi::emit_load_int_immediate(ctx.emitter, "x1", if hash { value_tag } else { stride });
        }
        crate::codegen_support::platform::Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", 0);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", if hash { value_tag } else { stride });
        }
    }
    abi::emit_call_label(ctx.emitter, if hash { "__rt_hash_new" } else { "__rt_array_new" });
    abi::emit_jump(ctx.emitter, &done);
    // The caller owns the returned result. An existing bound array is borrowed from its slot,
    // so retain it here; the freshly allocated arm already owns its one reference.
    ctx.emitter.label(&existing);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers PHP's string offset write through `__rt_str_offset_set`.
///
/// Operands are the subject string, the already-resolved integer offset, and the string value.
/// ARM64 passes the subject in `x1`/`x2`, the offset in `x0`, and the value in `x3`/`x4`;
/// x86_64 passes the subject in `rax`/`rdx`, the offset in `rcx`, and the value in `rdi`/`rsi`.
/// The result is the updated string in the target's string result pair.
fn lower_string_offset_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.len() != 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime string.offset_set expected 3 operands, got {}",
            inst.operands.len(),
        )));
    }
    let subject = expect_operand(inst, 0)?;
    let offset = expect_operand(inst, 1)?;
    let value = expect_operand(inst, 2)?;
    let (subject_ptr, subject_len, offset_reg, value_ptr, value_len) = match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => ("x1", "x2", "x0", "x3", "x4"),
        crate::codegen::platform::Arch::X86_64 => ("rax", "rdx", "rcx", "rdi", "rsi"),
    };
    // Plain frame-slot or register-home loads: none of them clobbers another argument register.
    ctx.load_string_value_to_regs(value, value_ptr, value_len)?;
    let offset_ty = ctx.load_value_to_reg(offset, offset_reg)?.codegen_repr();
    if !matches!(offset_ty, PhpType::Int | PhpType::Bool) {
        return Err(CodegenIrError::invalid_module(format!(
            "typed runtime string.offset_set expected an integer offset, got {:?}",
            offset_ty,
        )));
    }
    ctx.load_string_value_to_regs(subject, subject_ptr, subject_len)?;
    abi::emit_call_label(ctx.emitter, "__rt_str_offset_set");
    store_if_result(ctx, inst)
}

/// Maps a backend-neutral unary string operation to its concrete runtime symbol.
fn unary_string_symbol(runtime: UnaryStringRuntime) -> &'static str {
    match runtime {
        UnaryStringRuntime::AddSlashes => "__rt_addslashes",
        UnaryStringRuntime::Base64Encode => "__rt_base64_encode",
        UnaryStringRuntime::BinToHex => "__rt_bin2hex",
        UnaryStringRuntime::HexToBin => "__rt_hex2bin",
        UnaryStringRuntime::HtmlEntityDecode => "__rt_html_entity_decode",
        UnaryStringRuntime::NlToBr => "__rt_nl2br",
        UnaryStringRuntime::QuoteMeta => "__rt_quotemeta",
        UnaryStringRuntime::QuotedPrintableEncode => "__rt_quoted_printable_encode",
        UnaryStringRuntime::RawUrlDecode => "__rt_rawurldecode",
        UnaryStringRuntime::RawUrlEncode => "__rt_rawurlencode",
        UnaryStringRuntime::StripSlashes => "__rt_stripslashes",
        UnaryStringRuntime::StrRot13 => "__rt_str_rot13",
        UnaryStringRuntime::StrReverse => "__rt_strrev",
        UnaryStringRuntime::StrToLower => "__rt_strtolower",
        UnaryStringRuntime::StrToUpper => "__rt_strtoupper",
        UnaryStringRuntime::UrlDecode => "__rt_urldecode",
        UnaryStringRuntime::UrlEncode => "__rt_urlencode",
        UnaryStringRuntime::Utf8Encode => "__rt_utf8_encode",
        UnaryStringRuntime::Utf8Decode => "__rt_utf8_decode",
        UnaryStringRuntime::StripCSlashes => "__rt_stripcslashes",
        UnaryStringRuntime::QuotedPrintableDecode => "__rt_quoted_printable_decode",
        UnaryStringRuntime::ConvertUuencode => "__rt_convert_uuencode",
        UnaryStringRuntime::Soundex => "__rt_soundex",
    }
}
