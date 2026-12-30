//! Purpose:
//! Lowers typed static property loads and stores for the EIR backend.
//! Handles symbol-backed storage, late-static dispatch and eval fallback.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Scalar, string, array, object, buffer, pointer and inferred callable slots share typed
//!   storage helpers; buffer handles and pointers are plain words that own nothing.
//! - Named, lexical `self` and lexical `parent` receivers resolve declaring-class symbols.
//! - `static::` receivers use native class-id branches for generated classes and
//!   the eval native-frame override when late static scope points at an eval class.
//! - Typed static properties use the same high-word uninitialized sentinel as
//!   the emitted code before reads.

use crate::codegen::{abi, emit_box_current_value_as_mixed};
use crate::codegen::platform::Arch;
use crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL;
use crate::ir::{Immediate, Instruction, Op, ValueDef, ValueId};
use crate::names::static_property_symbol;
use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, PhpType};

use super::super::context::FunctionContext;
use super::{
    builtins, expect_data, expect_operand, load_value_to_first_int_arg, objects, property_values,
    store_if_result,
};
use crate::codegen::{CodegenIrError, Result};

/// Resolved direct static property metadata for symbol-backed storage.
struct StaticPropertySlot {
    declaring_class: String,
    property: String,
    php_type: PhpType,
    symbol: String,
    is_declared: bool,
    late_bound: bool,
    branches: Vec<StaticPropertyBranch>,
}

/// One runtime class-id branch for a late-bound static property slot.
struct StaticPropertyBranch {
    class_id: u64,
    declaring_class: String,
    private_inaccessible: bool,
}

/// Lowers a direct static property read into the current result register(s).
pub(super) fn lower_load_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if let Some((class_name, property)) = eval_dynamic_static_property_target(ctx, inst)? {
        return builtins::lower_eval_static_property_get(ctx, inst, &class_name, &property);
    }
    let slot = resolve_static_property_slot(ctx, inst, true)?;
    ensure_static_property_type_supported(&slot.php_type, inst)?;
    let eval_done_label = emit_eval_native_frame_static_property_get_if_needed(ctx, inst, &slot)?;
    if slot.late_bound && !slot.branches.is_empty() {
        let class_id_reg = class_id_work_reg(ctx.emitter);
        if emit_called_class_id_to_reg(ctx, class_id_reg)? {
            emit_dynamic_load_static_property_result(ctx, &slot, class_id_reg)?;
            store_if_result(ctx, inst)?;
            if let Some(done_label) = eval_done_label {
                ctx.emitter.label(&done_label);
            }
            return Ok(());
        }
    }
    emit_direct_load_static_property_result(ctx, &slot);
    store_if_result(ctx, inst)?;
    if let Some(done_label) = eval_done_label {
        ctx.emitter.label(&done_label);
    }
    Ok(())
}

/// Lowers an addressable native static-property slot for a synthetic reference local.
///
/// By-reference foreach uses the returned process-lifetime address as its relocation origin.
/// Stores through the alias therefore replace the static property's container pointer directly,
/// including copy-on-write and hash-growth replacements.
pub(super) fn lower_load_static_property_ref_cell(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if eval_dynamic_static_property_target(ctx, inst)?.is_some() {
        return Err(CodegenIrError::unsupported(
            "reference binding to an eval-defined static property",
        ));
    }
    let slot = resolve_static_property_slot(ctx, inst, true)?;
    ensure_static_property_type_supported(&slot.php_type, inst)?;
    if slot.late_bound && ctx.module.required_runtime_features.eval_bridge {
        return Err(CodegenIrError::unsupported(
            "reference binding to an eval-overridable late static property",
        ));
    }
    if slot.late_bound && !slot.branches.is_empty() {
        let class_id_reg = class_id_work_reg(ctx.emitter);
        if emit_called_class_id_to_reg(ctx, class_id_reg)? {
            emit_dynamic_static_property_ref_cell_result(ctx, &slot, class_id_reg)?;
            return store_if_result(ctx, inst);
        }
    }
    if slot.is_declared {
        emit_uninitialized_static_property_guard(ctx, &slot);
    }
    abi::emit_symbol_address(ctx.emitter, abi::int_result_reg(ctx.emitter), &slot.symbol);
    store_if_result(ctx, inst)
}



/// Returns an eval dynamic static-property target when no AOT class owns the receiver.
fn eval_dynamic_static_property_target(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<Option<(String, String)>> {
    if !builtins::has_eval_context(ctx) {
        return Ok(None);
    }
    let label = static_property_label(ctx, inst)?;
    let (receiver, property) = parse_static_property_label(label)?;
    let receiver = resolve_static_property_receiver(ctx, receiver, inst)?;
    if ctx.module.class_infos.contains_key(receiver.as_str()) {
        return Ok(None);
    }
    Ok(Some((receiver, property.to_string())))
}

/// Lowers a direct static property write from one SSA operand into symbol-backed storage.
pub(super) fn lower_store_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    if let Some((class_name, property)) = eval_dynamic_static_property_target(ctx, inst)? {
        return builtins::lower_eval_static_property_set(
            ctx,
            inst,
            value,
            &class_name,
            &property,
        );
    }
    let slot = resolve_static_property_slot(ctx, inst, true)?;
    ensure_static_property_type_supported(&slot.php_type, inst)?;
    let value_ty = ctx.value_php_type(value)?;
    ensure_static_property_value_supported(&slot, &value_ty, inst)?;
    let release_previous = !value_is_same_static_property_load(ctx, value, &slot)?;
    let transfer_owner = static_transfer_owner_offset(ctx, inst, &slot, &value_ty)?;
    let eval_done_label =
        emit_eval_native_frame_static_property_set_if_needed(ctx, inst, value, &slot)?;
    guard_static_object_store(ctx, value, &slot)?;
    load_static_property_store_value_to_result(ctx, value, &slot)?;
    if slot.late_bound && !slot.branches.is_empty() {
        let class_id_reg = class_id_work_reg(ctx.emitter);
        if emit_called_class_id_to_reg(ctx, class_id_reg)? {
            emit_dynamic_store_static_property_result(ctx, inst, &slot, class_id_reg, release_previous, transfer_owner)?;
            if let Some(done_label) = eval_done_label {
                ctx.emitter.label(&done_label);
            }
            return Ok(());
        }
    }
    emit_direct_store_static_property_result(ctx, inst, &slot, release_previous, transfer_owner)?;
    if let Some(done_label) = eval_done_label {
        ctx.emitter.label(&done_label);
    }
    Ok(())
}

/// Lowers a Reflection static property read, bypassing PHP member visibility.
pub(super) fn lower_load_reflection_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = resolve_static_property_slot(ctx, inst, false)?;
    ensure_static_property_type_supported(&slot.php_type, inst)?;
    emit_direct_load_static_property_result(ctx, &slot);
    store_if_result(ctx, inst)
}

/// Lowers a static-property initialization probe for ordinary PHP source.
///
/// The read below it (`lower_load_static_property`) emits a fatal guard for a typed slot that
/// is still uninitialized, so `S::$s ?? "d"` had no way to answer the default: the guard is
/// emitted in codegen rather than as an operation the lowering could branch on. This is that
/// operation. It differs from the Reflection probe only in ENFORCING visibility — Reflection is
/// allowed past a private slot and `??` is not.
pub(super) fn lower_static_property_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = resolve_static_property_slot(ctx, inst, true)?;
    emit_direct_static_property_initialized_result(ctx, &slot);
    store_if_result(ctx, inst)
}

/// Lowers a Reflection static-property initialization probe.
pub(super) fn lower_reflection_static_property_initialized(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let slot = resolve_static_property_slot(ctx, inst, false)?;
    emit_direct_static_property_initialized_result(ctx, &slot);
    store_if_result(ctx, inst)
}

/// Lowers a Reflection static property write, bypassing PHP member visibility.
pub(super) fn lower_store_reflection_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let slot = resolve_static_property_slot(ctx, inst, false)?;
    ensure_static_property_type_supported(&slot.php_type, inst)?;
    let value_ty = ctx.value_php_type(value)?;
    ensure_static_property_value_supported(&slot, &value_ty, inst)?;
    guard_static_object_store(ctx, value, &slot)?;
    load_static_property_store_value_to_result(ctx, value, &slot)?;
    let release_previous = !value_is_same_static_property_load(ctx, value, &slot)?;
    let transfer_owner = static_transfer_owner_offset(ctx, inst, &slot, &value_ty)?;
    emit_direct_store_static_property_result(ctx, inst, &slot, release_previous, transfer_owner)?;
    Ok(())
}

/// Checks a declared static object slot before materializing or replacing its old value.
fn guard_static_object_store(
    ctx: &mut FunctionContext<'_>, value: ValueId, slot: &StaticPropertySlot,
) -> Result<()> {
    if !slot.is_declared || !crate::types::builtin_classes::native_object_sink_needs_null_guard(
        &slot.php_type, &ctx.module.class_infos, &ctx.module.interface_infos,
    ) { return Ok(()); }
    if !slot.late_bound || slot.branches.is_empty() {
        return property_values::emit_nonnull_object_store_guard(ctx, value, &slot.php_type,
            &static_object_null_message(slot));
    }
    super::predicates::emit_is_null_result(ctx, value)?;
    let accepted = ctx.next_label("static_object_property_nonnull");
    abi::emit_branch_if_int_result_zero(ctx.emitter, &accepted);
    let class_id_reg = class_id_work_reg(ctx.emitter);
    let mut labels = Vec::new();
    if emit_called_class_id_to_reg(ctx, class_id_reg)? {
        for branch in &slot.branches {
            let label = ctx.next_label("static_object_property_null_branch");
            emit_branch_if_class_id_matches(ctx, class_id_reg, branch.class_id, &label);
            labels.push((label, branch));
        }
    }
    super::exceptions::emit_type_error(ctx, &static_object_null_message(slot));
    for (label, branch) in labels {
        ctx.emitter.label(&label);
        if branch.private_inaccessible {
            emit_private_static_property_access_fatal(ctx);
        } else {
            let branch_slot = branch_static_property_slot(ctx, slot, branch);
            super::exceptions::emit_type_error(ctx, &static_object_null_message(&branch_slot));
        }
    }
    ctx.emitter.label(&accepted);
    Ok(())
}

/// Names the property owner selected for a rejected null static-property write.
fn static_object_null_message(slot: &StaticPropertySlot) -> String {
    format!("Cannot assign null to property {}::${} of type {}", slot.declaring_class, slot.property,
        crate::types::diagnostic_names::php_type_name(&slot.php_type))
}

/// Returns true when a store writes back the same static slot it just loaded.
fn value_is_same_static_property_load(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    slot: &StaticPropertySlot,
) -> Result<bool> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(false);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    if !matches!(
        inst_ref.op,
        crate::ir::Op::LoadStaticProperty | crate::ir::Op::LoadReflectionStaticProperty
    ) {
        return Ok(false);
    }
    let enforce_visibility = inst_ref.op == crate::ir::Op::LoadStaticProperty;
    Ok(resolve_static_property_slot(ctx, inst_ref, enforce_visibility)?.symbol == slot.symbol)
}

/// Resolves a static property immediate into declaring-class symbol metadata.
fn resolve_static_property_slot(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    enforce_visibility: bool,
) -> Result<StaticPropertySlot> {
    let label = static_property_label(ctx, inst)?;
    let (receiver, property) = parse_static_property_label(label)?;
    let receiver = resolve_static_property_receiver(ctx, receiver, inst)?;
    let class_info = ctx
        .module
        .class_infos
        .get(receiver.as_str())
        .ok_or_else(|| CodegenIrError::unsupported(format!("unknown static property class {}", receiver)))?;
    let Some((_, php_type)) = class_info
        .static_properties
        .iter()
        .find(|(name, _)| name == property)
    else {
        return Err(CodegenIrError::unsupported(format!(
            "{} for missing static property {}::${}",
            inst.op.name(),
            receiver,
            property
        )));
    };
    let declaring_class = class_info
        .static_property_declaring_classes
        .get(property)
        .map(String::as_str)
        .unwrap_or(receiver.as_str());
    let declaring_info = ctx
        .module
        .class_infos
        .get(declaring_class)
        .ok_or_else(|| CodegenIrError::unsupported(format!("unknown static property declaring class {}", declaring_class)))?;
    if enforce_visibility {
        ensure_static_property_visibility(ctx, declaring_class, property, declaring_info, inst)?;
    }
    let (raw_receiver, _) = parse_static_property_label(label)?;
    let late_bound = raw_receiver.trim_start_matches('\\') == "static";
    let branches = dynamic_static_property_branches(ctx, late_bound, property, declaring_class);
    Ok(StaticPropertySlot {
        declaring_class: declaring_class.to_string(),
        property: property.to_string(),
        php_type: php_type.clone(),
        symbol: static_property_symbol(declaring_class, property),
        is_declared: declaring_info.declared_static_properties.contains(property),
        late_bound,
        branches,
    })
}

/// Resolves named, `self`, and `parent` receivers for direct static property access.
fn resolve_static_property_receiver(
    ctx: &FunctionContext<'_>,
    receiver: &str,
    inst: &Instruction,
) -> Result<String> {
    let receiver = receiver.trim_start_matches('\\');
    match receiver {
        "self" => super::current_method_class(ctx).map(str::to_string),
        "parent" => {
            let class_name = super::current_method_class(ctx)?;
            ctx.module
                .class_infos
                .get(class_name)
                .and_then(|class| class.parent.clone())
                .ok_or_else(|| CodegenIrError::unsupported(format!(
                    "{} for parent static receiver outside class with parent for {}",
                    inst.op.name(),
                    ctx.function.name
                )))
        }
        "static" => super::current_method_class(ctx).map(str::to_string),
        _ => Ok(receiver.to_string()),
    }
}

/// Emits a direct static property read from the fallback declaring-class symbol.
fn emit_direct_load_static_property_result(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
) {
    if slot.is_declared {
        emit_uninitialized_static_property_guard(ctx, slot);
    }
    if slot.php_type.codegen_repr() == PhpType::Mixed {
        crate::codegen_support::runtime::reference_cells::load_mixed_static_value(
            ctx.emitter, &slot.symbol, ctx.module.required_runtime_features.native_reference_validation,
        );
    } else {
        abi::emit_load_symbol_to_result(ctx.emitter, &slot.symbol, &slot.php_type);
    }
}

/// Emits `true` when the static-property slot is initialized.
fn emit_direct_static_property_initialized_result(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
) {
    if !slot.is_declared {
        abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
        return;
    }
    emit_static_property_initialized_bool(ctx, slot);
}

/// Locates the optional unwind parking slot whose boxed owner this store transfers.
fn static_transfer_owner_offset(
    ctx: &FunctionContext<'_>, inst: &Instruction, slot: &StaticPropertySlot, source_ty: &PhpType,
) -> Result<Option<usize>> {
    if slot.php_type.codegen_repr() != PhpType::Mixed || source_ty.codegen_repr() != PhpType::Mixed {
        return Ok(None);
    }
    let Some(owner) = inst.operands.get(2) else { return Ok(None); };
    let Some(value) = ctx.function.value(*owner) else {
        return Err(CodegenIrError::invalid_module("static transfer owner is missing"));
    };
    let ValueDef::Instruction { inst, .. } = value.def else {
        return Err(CodegenIrError::invalid_module("static transfer owner must load its parking slot"));
    };
    let instruction = ctx.function.instruction(inst).unwrap();
    if instruction.op != Op::LoadLocal {
        return Err(CodegenIrError::invalid_module("static transfer owner must load its parking slot"));
    }
    let Some(Immediate::LocalSlot(slot)) = instruction.immediate else {
        return Err(CodegenIrError::invalid_module("static transfer owner needs a parking slot"));
    };
    if ctx.local_kind(slot)? != crate::ir::LocalKind::OwnedTemp {
        return Err(CodegenIrError::invalid_module("static transfer owner must be an unwind parking slot"));
    }
    ctx.local_offset(slot).map(Some)
}

/// Emits a direct static property store into the fallback declaring-class symbol.
fn emit_direct_store_static_property_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    slot: &StaticPropertySlot,
    release_previous: bool,
    transfer_owner: Option<usize>,
) -> Result<()> {
    if slot.php_type.codegen_repr() == PhpType::Mixed {
        let done = super::local_stores::emit_static_if_managed(ctx, inst, &slot.symbol, transfer_owner)?;
        let prefix = ctx.next_label("static_mixed_reference_store");
        crate::codegen_support::runtime::reference_cells::publish_mixed_symbol(
            ctx.emitter, &slot.symbol, release_previous, transfer_owner, &prefix,
        );
        if let Some(done) = done { ctx.emitter.label(&done); }
        return Ok(());
    }
    abi::emit_store_result_to_symbol(ctx.emitter, &slot.symbol, &slot.php_type, release_previous);
    clear_uninitialized_marker_after_static_store(ctx, &slot.symbol, &slot.php_type);
    Ok(())
}

/// Compares a typed static-property marker with the uninitialized sentinel.
fn emit_static_property_initialized_bool(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
) {
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, marker_reg, &slot.symbol, 8);
    abi::emit_load_int_immediate(ctx.emitter, sentinel_reg, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // compare the static property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction("cset x0, ne");                             // materialize true when the static property is initialized
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // compare the static property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction("setne al");                                // materialize true when the static property is initialized
            ctx.emitter.instruction("movzx rax, al");                           // widen the initialization flag into the integer result register
        }
    }
}

/// Loads the forwarded called-class id into `dest_reg` when the current frame has it.
fn emit_called_class_id_to_reg(
    ctx: &mut FunctionContext<'_>,
    dest_reg: &str,
) -> Result<bool> {
    let Some(slot) = ctx.local_slot_by_name(crate::names::CALLED_CLASS_ID_LOCAL) else {
        return Ok(false);
    };
    let offset = ctx.local_offset(slot)?;
    abi::load_at_offset(ctx.emitter, dest_reg, offset);
    Ok(true)
}

/// Emits an eval late-static override read before falling back to native slots.
fn emit_eval_native_frame_static_property_get_if_needed(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    slot: &StaticPropertySlot,
) -> Result<Option<String>> {
    if !slot.late_bound || !ctx.module.required_runtime_features.eval_bridge {
        return Ok(None);
    }
    let frame_class = super::current_method_class(ctx)?.to_string();
    let no_override_label = ctx.next_label("eval_late_static_prop_get_no_override");
    let done_label = ctx.next_label("eval_late_static_prop_get_done");
    builtins::lower_eval_native_frame_static_property_get(
        ctx,
        inst,
        &frame_class,
        &slot.property,
        &no_override_label,
        &done_label,
    )?;
    ctx.emitter.label(&no_override_label);
    Ok(Some(done_label))
}

/// Emits an eval late-static override write before falling back to native slots.
fn emit_eval_native_frame_static_property_set_if_needed(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    value: ValueId,
    slot: &StaticPropertySlot,
) -> Result<Option<String>> {
    if !slot.late_bound || !ctx.module.required_runtime_features.eval_bridge {
        return Ok(None);
    }
    let frame_class = super::current_method_class(ctx)?.to_string();
    let no_override_label = ctx.next_label("eval_late_static_prop_set_no_override");
    let done_label = ctx.next_label("eval_late_static_prop_set_done");
    builtins::lower_eval_native_frame_static_property_set(
        ctx,
        inst,
        value,
        &frame_class,
        &slot.property,
        &no_override_label,
        &done_label,
    )?;
    ctx.emitter.label(&no_override_label);
    Ok(Some(done_label))
}

/// Emits a late-bound static property read selected by the runtime called-class id.
fn emit_dynamic_load_static_property_result(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
    class_id_reg: &str,
) -> Result<()> {
    let done = ctx.next_label("static_prop_load_done");
    let mut labels = Vec::new();
    for branch in &slot.branches {
        let label = ctx.next_label("static_prop_load_branch");
        emit_branch_if_class_id_matches(ctx, class_id_reg, branch.class_id, &label);
        labels.push((label, branch));
    }
    emit_direct_load_static_property_result(ctx, slot);
    abi::emit_jump(ctx.emitter, &done);
    for (label, branch) in labels {
        ctx.emitter.label(&label);
        if branch.private_inaccessible {
            emit_private_static_property_access_fatal(ctx);
            continue;
        }
        let branch_slot = branch_static_property_slot(ctx, slot, branch);
        emit_direct_load_static_property_result(ctx, &branch_slot);
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits the address of the late-bound native static-property slot selected at runtime.
fn emit_dynamic_static_property_ref_cell_result(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
    class_id_reg: &str,
) -> Result<()> {
    let done = ctx.next_label("static_prop_ref_cell_done");
    let result_reg = abi::int_result_reg(ctx.emitter);
    let mut labels = Vec::new();
    for branch in &slot.branches {
        let label = ctx.next_label("static_prop_ref_cell_branch");
        emit_branch_if_class_id_matches(ctx, class_id_reg, branch.class_id, &label);
        labels.push((label, branch));
    }
    if slot.is_declared {
        emit_uninitialized_static_property_guard(ctx, slot);
    }
    abi::emit_symbol_address(ctx.emitter, result_reg, &slot.symbol);
    abi::emit_jump(ctx.emitter, &done);
    for (label, branch) in labels {
        ctx.emitter.label(&label);
        if branch.private_inaccessible {
            emit_private_static_property_access_fatal(ctx);
            continue;
        }
        let branch_slot = branch_static_property_slot(ctx, slot, branch);
        if branch_slot.is_declared {
            emit_uninitialized_static_property_guard(ctx, &branch_slot);
        }
        abi::emit_symbol_address(ctx.emitter, result_reg, &branch_slot.symbol);
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Emits a late-bound static property store selected by the runtime called-class id.
fn emit_dynamic_store_static_property_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    slot: &StaticPropertySlot,
    class_id_reg: &str,
    release_previous: bool,
    transfer_owner: Option<usize>,
) -> Result<()> {
    let done = ctx.next_label("static_prop_store_done");
    let mut labels = Vec::new();
    for branch in &slot.branches {
        let label = ctx.next_label("static_prop_store_branch");
        emit_branch_if_class_id_matches(ctx, class_id_reg, branch.class_id, &label);
        labels.push((label, branch));
    }
    emit_direct_store_static_property_result(ctx, inst, slot, release_previous, transfer_owner)?;
    abi::emit_jump(ctx.emitter, &done);
    for (label, branch) in labels {
        ctx.emitter.label(&label);
        if branch.private_inaccessible {
            emit_private_static_property_access_fatal(ctx);
            continue;
        }
        let branch_slot = branch_static_property_slot(ctx, slot, branch);
        emit_direct_store_static_property_result(ctx, inst, &branch_slot, release_previous, transfer_owner)?;
        abi::emit_jump(ctx.emitter, &done);
    }
    ctx.emitter.label(&done);
    Ok(())
}

/// Builds direct symbol metadata for one redeclared late-bound static property branch.
fn branch_static_property_slot(
    ctx: &FunctionContext<'_>,
    fallback: &StaticPropertySlot,
    branch: &StaticPropertyBranch,
) -> StaticPropertySlot {
    let is_declared = ctx
        .module
        .class_infos
        .get(&branch.declaring_class)
        .is_some_and(|class_info| class_info.declared_static_properties.contains(&fallback.property));
    StaticPropertySlot {
        declaring_class: branch.declaring_class.clone(),
        property: fallback.property.clone(),
        php_type: fallback.php_type.clone(),
        symbol: static_property_symbol(&branch.declaring_class, &fallback.property),
        is_declared,
        late_bound: false,
        branches: Vec::new(),
    }
}

/// Clears the typed-property high word after a successful static property store.
fn clear_uninitialized_marker_after_static_store(
    ctx: &mut FunctionContext<'_>,
    symbol: &str,
    ty: &PhpType,
) {
    if !matches!(ty.codegen_repr(), PhpType::Str | PhpType::TaggedScalar) {
        abi::emit_store_zero_to_symbol(ctx.emitter, symbol, 8);
    }
}

/// Emits a conditional branch when the runtime called-class id matches `class_id`.
fn emit_branch_if_class_id_matches(
    ctx: &mut FunctionContext<'_>,
    class_id_reg: &str,
    class_id: u64,
    label: &str,
) {
    let compare_reg = class_id_compare_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, compare_reg, class_id as i64);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // compare the called class id to a redeclared static property owner
                &format!("cmp {}, {}", class_id_reg, compare_reg)
            );
            ctx.emitter.instruction(&format!("b.eq {}", label));                // use this static property slot when the called class id matches
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // compare the called class id to a redeclared static property owner
                &format!("cmp {}, {}", class_id_reg, compare_reg)
            );
            ctx.emitter.instruction(&format!("je {}", label));                  // use this static property slot when the called class id matches
        }
    }
}

/// Returns the scratch register that carries the runtime called-class id.
fn class_id_work_reg(emitter: &crate::codegen::emit::Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x13",
        Arch::X86_64 => "r13",
    }
}

/// Returns the scratch register used for class-id branch comparisons.
fn class_id_compare_reg(emitter: &crate::codegen::emit::Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x14",
        Arch::X86_64 => "r14",
    }
}

/// Collects redeclared static property slots reachable from a late-bound receiver.
fn dynamic_static_property_branches(
    ctx: &FunctionContext<'_>,
    late_bound: bool,
    property: &str,
    fallback_declaring_class: &str,
) -> Vec<StaticPropertyBranch> {
    if !late_bound {
        return Vec::new();
    }
    let Ok(base_class) = super::current_method_class(ctx) else {
        return Vec::new();
    };
    let mut branches = Vec::new();
    for (class_name, class_info) in &ctx.module.class_infos {
        if !is_same_or_descendant(ctx, class_name, base_class) {
            continue;
        }
        let Some(declaring_class) = class_info.static_property_declaring_classes.get(property) else {
            continue;
        };
        if declaring_class == fallback_declaring_class {
            continue;
        }
        let visibility = class_info
            .static_property_visibilities
            .get(property)
            .unwrap_or(&Visibility::Public);
        branches.push(StaticPropertyBranch {
            class_id: class_info.class_id,
            declaring_class: declaring_class.clone(),
            private_inaccessible: matches!(visibility, Visibility::Private)
                && declaring_class.as_str() != base_class,
        });
    }
    branches.sort_by_key(|branch| branch.class_id);
    branches.dedup_by_key(|branch| branch.class_id);
    branches
}

/// Returns true when `class_name` is the base class or one of its descendants.
fn is_same_or_descendant(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    ancestor: &str,
) -> bool {
    let mut cursor = Some(class_name);
    while let Some(name) = cursor {
        if name == ancestor {
            return true;
        }
        cursor = ctx
            .module
            .class_infos
            .get(name)
            .and_then(|class_info| class_info.parent.as_deref());
    }
    false
}

/// Emits a PHP fatal for late-bound private static property access.
fn emit_private_static_property_access_fatal(ctx: &mut FunctionContext<'_>) {
    let message = "Fatal error: Cannot access private static property\n";
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");                              // select stderr for the private static-property fatal
            abi::emit_symbol_address(ctx.emitter, "x1", &message_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", message_len));      // pass the fatal diagnostic byte length to write()
            ctx.emitter.syscall(4);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rsi", &message_label);
            ctx.emitter.instruction(&format!("mov edx, {}", message_len));      // pass the fatal diagnostic byte length to write()
            ctx.emitter.instruction("mov edi, 2");                              // select stderr for the private static-property fatal
            ctx.emitter.instruction("mov eax, 1");                              // select Linux write syscall
            ctx.emitter.instruction("syscall");                                 // write the private static-property fatal diagnostic
        }
    }
    abi::emit_exit(ctx.emitter, 1);
}

/// Resolves the instruction string immediate that encodes `Class::property`.
fn static_property_label<'a>(
    ctx: &'a FunctionContext<'_>,
    inst: &Instruction,
) -> Result<&'a str> {
    let data = expect_data(inst)?;
    ctx.module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))
}

/// Splits a static property immediate into receiver and property names.
fn parse_static_property_label(label: &str) -> Result<(&str, &str)> {
    label.rsplit_once("::").ok_or_else(|| {
        CodegenIrError::invalid_module(format!("invalid static property label '{}'", label))
    })
}

/// Verifies that the current class context may access a static property.
fn ensure_static_property_visibility(
    ctx: &FunctionContext<'_>,
    declaring_class: &str,
    property: &str,
    declaring_info: &ClassInfo,
    inst: &Instruction,
) -> Result<()> {
    let visibility = declaring_info
        .static_property_visibilities
        .get(property)
        .unwrap_or(&Visibility::Public);
    if static_property_is_visible(ctx, declaring_class, visibility) {
        Ok(())
    } else {
        Err(CodegenIrError::unsupported(format!(
            "{} for non-public static property {}::${}",
            inst.op.name(),
            declaring_class,
            property
        )))
    }
}

/// Returns true when the current EIR function has access to the member visibility.
fn static_property_is_visible(
    ctx: &FunctionContext<'_>,
    declaring_class: &str,
    visibility: &Visibility,
) -> bool {
    match visibility {
        Visibility::Public => true,
        Visibility::Private => super::current_method_class(ctx)
            .is_ok_and(|current| current == declaring_class),
        Visibility::Protected => super::current_method_class(ctx).is_ok_and(|current| {
            current == declaring_class || is_same_or_descendant(ctx, current, declaring_class)
        }),
    }
}

/// Verifies that this slice knows how to represent the static property type.
///
/// `PhpType::Callable` is accepted for inferred untyped static properties (a property with no
/// declared type whose method-body writes settle on a closure/first-class callable). This does
/// not introduce a PHP callable-typed static property syntax; it only lets a settled Callable
/// slot lower its symbol-backed load/store through the descriptor-aware paths.
///
/// `buffer<T>` handles and `ptr`/`ptr<T>` addresses are one plain word that owns nothing, as in
/// an instance property slot: a store overwrites the word without releasing or freeing the
/// previous buffer, and a read copies the word out.
fn ensure_static_property_type_supported(php_type: &PhpType, inst: &Instruction) -> Result<()> {
    match php_type {
        PhpType::Bool
        | PhpType::Int
        | PhpType::Float
        | PhpType::Str
        | PhpType::Void
        | PhpType::Never
        | PhpType::Mixed
        | PhpType::Union(_)
        | PhpType::Array(_)
        | PhpType::AssocArray { .. }
        | PhpType::Buffer(_)
        | PhpType::Pointer(_)
        | PhpType::Callable
        | PhpType::Iterable
        | PhpType::Object(_) => Ok(()),
        _ => Err(CodegenIrError::unsupported(format!(
            "{} for static property PHP type {:?}",
            inst.op.name(),
            php_type
        ))),
    }
}

/// Verifies the assigned value already has the static property storage representation.
fn ensure_static_property_value_supported(
    slot: &StaticPropertySlot,
    value_ty: &PhpType,
    inst: &Instruction,
) -> Result<()> {
    if value_ty == &slot.php_type {
        return Ok(());
    }
    if matches!((value_ty.codegen_repr(), slot.php_type.codegen_repr()),
        (PhpType::Object(_), PhpType::Object(_))) {
        return Ok(());
    }
    if can_store_value_as_tagged_scalar_static_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if matches!(slot.php_type.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return Ok(());
    }
    if slot.php_type.codegen_repr() == PhpType::Iterable
        && matches!(
            value_ty.codegen_repr(),
            PhpType::Mixed
                | PhpType::Union(_)
                | PhpType::Iterable
                | PhpType::Array(_)
                | PhpType::AssocArray { .. }
                | PhpType::Object(_)
        )
    {
        return Ok(());
    }
    // A `?ptr<T>` slot is one raw pointer word (null is address 0), and any pointer fits any
    // pointer slot once the checker has accepted the assignment. Arrays and hashes of pointer
    // words share one storage whatever their element's target or nullability.
    if matches!(
        (value_ty.codegen_repr(), slot.php_type.codegen_repr()),
        (PhpType::Pointer(_), PhpType::Pointer(_))
    ) || pointer_word_containers(value_ty, &slot.php_type)
    {
        return Ok(());
    }
    if matches!(slot.php_type.codegen_repr(), PhpType::Int)
        && matches!(value_ty.codegen_repr(), PhpType::Mixed)
    {
        return Ok(());
    }
    if is_empty_array_for_array_static_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if can_coerce_mixed_to_scalar_static_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if property_values::can_unbox_mixed_to_object_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    Err(CodegenIrError::unsupported(format!(
        "{} assigning PHP type {:?} to {}::${} with PHP type {:?}",
        inst.op.name(),
        value_ty,
        slot.declaring_class,
        slot.property,
        slot.php_type
    )))
}

/// Returns true when both types are arrays (or both hashes) whose elements are pointer words.
fn pointer_word_containers(value_ty: &PhpType, slot_ty: &PhpType) -> bool {
    let is_pointer = |ty: &PhpType| matches!(ty.codegen_repr(), PhpType::Pointer(_));
    match (value_ty.codegen_repr(), slot_ty.codegen_repr()) {
        (PhpType::Array(value_elem), PhpType::Array(slot_elem)) => {
            is_pointer(&value_elem) && is_pointer(&slot_elem)
        }
        (PhpType::AssocArray { value: value_elem, .. }, PhpType::AssocArray { value: slot_elem, .. }) => {
            is_pointer(&value_elem) && is_pointer(&slot_elem)
        }
        _ => false,
    }
}

/// Returns true when an empty array literal initializes a typed static array property.
fn is_empty_array_for_array_static_property(value_ty: &PhpType, slot_ty: &PhpType) -> bool {
    let PhpType::Array(value_elem) = value_ty.codegen_repr() else {
        return false;
    };
    if !matches!(slot_ty.codegen_repr(), PhpType::Array(_)) {
        return false;
    }
    matches!(value_elem.codegen_repr(), PhpType::Never | PhpType::Void)
}

/// Returns true when a boxed Mixed value can be coerced before a scalar or `?ptr<T>`
/// static-property store.
///
/// A `?ptr<T>` slot casts the value like an int, so PHP null becomes address 0 (reflection
/// setters pass Mixed values through); a plain `ptr<T>` slot stays refused, as for instance
/// properties.
fn can_coerce_mixed_to_scalar_static_property(value_ty: &PhpType, slot_ty: &PhpType) -> bool {
    matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && (crate::types::is_nullable_pointer_type(slot_ty)
            || matches!(
                slot_ty.codegen_repr(),
                PhpType::Int | PhpType::Bool | PhpType::Float | PhpType::Str
            ))
}

/// Returns true when a value can materialize the inline nullable-int static-property shape.
fn can_store_value_as_tagged_scalar_static_property(
    value_ty: &PhpType,
    slot_ty: &PhpType,
) -> bool {
    if slot_ty.codegen_repr() != PhpType::TaggedScalar {
        return false;
    }
    matches!(
        value_ty.codegen_repr(),
        PhpType::Int
            | PhpType::Bool
            | PhpType::Callable
            | PhpType::Void
            | PhpType::Never
            | PhpType::TaggedScalar
            | PhpType::Mixed
            | PhpType::Union(_)
    )
}

/// Loads a value in the register shape required by the target static-property slot.
fn load_static_property_store_value_to_result(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &StaticPropertySlot,
) -> Result<()> {
    let slot_ty = &slot.php_type;
    let value_ty = ctx.value_php_type(value)?;
    if slot_ty.codegen_repr() == PhpType::TaggedScalar {
        match value_ty.codegen_repr() {
            PhpType::TaggedScalar => {
                ctx.load_value_to_result(value)?;
            }
            PhpType::Int | PhpType::Bool | PhpType::Callable => {
                ctx.load_value_to_result(value)?;
                crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
            }
            PhpType::Void | PhpType::Never => {
                crate::codegen::sentinels::emit_tagged_scalar_null(ctx.emitter);
            }
            PhpType::Mixed | PhpType::Union(_) => {
                ctx.load_value_to_result(value)?;
                emit_mixed_result_as_tagged_scalar(ctx);
            }
            other => {
                return Err(CodegenIrError::unsupported(format!(
                    "static property tagged-scalar store from PHP type {:?}",
                    other
                )))
            }
        }
        return Ok(());
    }
    if matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        if slot_ty.codegen_repr() == PhpType::Str {
            // A declared `string` slot applies weak-mode typing: scalars convert, stringable
            // objects go through `__toString`, and null/arrays/resources/non-stringable objects
            // throw the TypeError an instance typed property throws. `__rt_mixed_cast_string`
            // alone stringifies all of them (and leaks the object conversion), so guard first
            // (#3265).
            emit_static_string_property_mixed_guard(ctx, value, slot)?;
            let string = ctx.next_label("static_store_string_payload");
            let persist = ctx.next_label("static_store_string_persist");
            ctx.load_value_to_result(value)?;
            abi::emit_owned_mixed_string(ctx.emitter, &string, &persist);
            return Ok(());
        }
        load_value_to_first_int_arg(ctx, value)?;
        match slot_ty.codegen_repr() {
            PhpType::Int => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int"),
            // A `?ptr<T>` slot stores the address word, cast like an int: PHP null becomes 0.
            // The slot keeps no pointer to the box, so an adopted source is retired here.
            PhpType::Pointer(_) => {
                abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_int");
                objects::release_adopted_mixed_source(ctx, value, &PhpType::Int)?;
            }
            PhpType::Bool => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_bool"),
            PhpType::Float => abi::emit_call_label(ctx.emitter, "__rt_mixed_cast_float"),
            // An object slot stores the unboxed object POINTER, retained on its own, so the
            // adopted cell keeps no owner here. Without this release a declared static object
            // property leaked one boxed cell and its payload owner per runtime-shaped write.
            PhpType::Object(_) => {
                property_values::emit_mixed_object_for_property_store(ctx);
                objects::release_adopted_mixed_source(ctx, value, &PhpType::Object(String::new()))?;
            }
            // An iterable symbol owns the unboxed array or Traversable payload, never the
            // transient Mixed cell that carried it across the typed-property boundary.
            PhpType::Iterable => {
                objects::emit_mixed_iterable_for_property_store(ctx);
                objects::release_adopted_mixed_source(ctx, value, &PhpType::Iterable)?;
            }
            _ => {}
        }
        return Ok(());
    }
    ctx.load_value_to_result(value)?;
    let box_ty = ctx.mixed_box_type(value)?;
    let staged = if matches!(
        slot_ty.codegen_repr(),
        PhpType::Str | PhpType::Mixed | PhpType::Union(_)
    ) && value_ty.codegen_repr() == PhpType::Str
    {
        let (pointer_reg, length_reg) = abi::string_result_regs(ctx.emitter);
        super::ownership::stage_string_byte_view(ctx, value, pointer_reg, length_reg)
    } else {
        false
    };
    if staged && slot_ty.codegen_repr() == PhpType::Str {
        abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    }
    box_static_property_value_if_needed(ctx, slot_ty, &box_ty);
    super::ownership::release_string_byte_stage(ctx, staged);
    Ok(())
}

/// Reorders `__rt_mixed_unbox` output into the tagged-scalar result register pair.
fn emit_mixed_result_as_tagged_scalar(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x9, x0");                              // preserve the unboxed Mixed tag before moving the payload
            ctx.emitter.instruction("mov x0, x1");                              // place the unboxed payload into the tagged-scalar payload register
            ctx.emitter.instruction("mov x1, x9");                              // place the unboxed Mixed tag into the tagged-scalar tag register
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // preserve the unboxed Mixed tag before moving the payload
            ctx.emitter.instruction("mov rax, rdi");                            // place the unboxed payload into the tagged-scalar payload register
            ctx.emitter.instruction("mov rdx, r10");                            // place the unboxed Mixed tag into the tagged-scalar tag register
        }
    }
}

/// Boxes concrete values when the static property storage is Mixed/Union.
fn box_static_property_value_if_needed(
    ctx: &mut FunctionContext<'_>,
    slot_ty: &PhpType,
    value_ty: &PhpType,
) {
    if matches!(slot_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
        && !matches!(value_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
    {
        emit_box_current_value_as_mixed(ctx.emitter, value_ty);
    }
}

/// Emits a fatal guard for reads from uninitialized typed static properties.
fn emit_uninitialized_static_property_guard(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
) {
    let initialized_label = ctx.next_label("static_prop_initialized");
    let marker_reg = abi::secondary_scratch_reg(ctx.emitter);
    let sentinel_reg = abi::tertiary_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, marker_reg, &slot.symbol, 8);
    abi::emit_load_int_immediate(ctx.emitter, sentinel_reg, UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(                                            // compare the static property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction(&format!("b.ne {}", initialized_label));    // continue the static property read once the slot has been initialized
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(                                            // compare the static property marker against the uninitialized sentinel
                &format!("cmp {}, {}", marker_reg, sentinel_reg)
            );
            ctx.emitter.instruction(&format!("jne {}", initialized_label));     // continue the static property read once the slot has been initialized
        }
    }
    emit_uninitialized_static_property_fatal(ctx, slot);
    ctx.emitter.label(&initialized_label);
}

/// Emits the runtime throw for an uninitialized typed static-property read.
///
/// Constructs an `Error` object with the diagnostic message, publishes it to
/// `_exc_value`, and branches to `__rt_throw_current` so surrounding try/catch
/// blocks can observe and catch it. When no handler is registered, the uncaught
/// fast path prints the specific fatal diagnostic and exits, preserving the old behavior.
fn emit_uninitialized_static_property_fatal(
    ctx: &mut FunctionContext<'_>,
    slot: &StaticPropertySlot,
) {
    let message = format!(
        "Typed static property {}::${} must not be accessed before initialization",
        slot.declaring_class, slot.property
    );
    let fatal_message = format!("Fatal error: {}\n", message);
    let (fatal_label, fatal_len) = ctx.data.add_string(fatal_message.as_bytes());
    emit_uninitialized_static_property_uncaught_fatal_if_no_handler(
        ctx,
        &fatal_label,
        fatal_len,
    );
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #56");                             // request Throwable payload storage (message/code/previous)
            ctx.emitter.instruction("bl __rt_heap_alloc");                      // allocate the Error object payload
            ctx.emitter.instruction("mov x9, #6");                              // heap kind 6 = object instance
            ctx.emitter.instruction("str x9, [x0, #-8]");                       // stamp allocation as a runtime object
            ctx.emitter.instruction("bl __rt_object_handle_acquire");           // bind the new object to its PHP object handle
            abi::emit_symbol_address(ctx.emitter, "x9", "_spl_error_class_id");   // load Error's runtime class id symbol
            ctx.emitter.instruction("ldr x9, [x9]");                            // load Error's runtime class id for this program
            ctx.emitter.instruction("str x9, [x0]");                            // store class id at the object header
            abi::emit_symbol_address(ctx.emitter, "x9", &message_label);          // materialize static Error message pointer
            ctx.emitter.instruction("str x9, [x0, #8]");                        // store static Error message pointer
            ctx.emitter.instruction(&format!("mov x9, #{}", message_len));      // load Error message length
            ctx.emitter.instruction("str x9, [x0, #16]");                       // store exception message length
            ctx.emitter.instruction("str xzr, [x0, #24]");                      // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "x0");
            ctx.emitter.instruction("str xzr, [x0, #40]");                      // previous defaults to null
            abi::emit_symbol_address(ctx.emitter, "x9", "_exc_value");             // materialize the active exception cell
            ctx.emitter.instruction("str x0, [x9]");                            // publish the active exception object
            ctx.emitter.instruction("b __rt_throw_current");                    // enter the standard exception unwinder
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve caller frame pointer for exception allocation
            ctx.emitter.instruction("mov rbp, rsp");                            // establish aligned helper frame
            ctx.emitter.instruction("sub rsp, 16");                             // keep the nested heap allocation call 16-byte aligned
            ctx.emitter.instruction("mov rax, 56");                             // request Throwable payload storage (message/code/previous)
            ctx.emitter.instruction("call __rt_heap_alloc");                    // allocate the Error object payload
            ctx.emitter.instruction(                                            // materialize the canonical x86_64 Throwable heap-kind word
                &format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))
            );
            ctx.emitter.instruction("mov QWORD PTR [rax - 8], r10");            // stamp allocation as a runtime object
            ctx.emitter.instruction("call __rt_object_handle_acquire");         // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_spl_error_class_id", 0); // load Error's runtime class id for this program
            ctx.emitter.instruction("mov QWORD PTR [rax], r10");                // store class id at the object header
            abi::emit_symbol_address(ctx.emitter, "r10", &message_label);          // materialize static Error message pointer
            ctx.emitter.instruction("mov QWORD PTR [rax + 8], r10");            // store static Error message pointer
            ctx.emitter.instruction(                                            // store Error message length
                &format!("mov QWORD PTR [rax + 16], {}", message_len)
            );
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], 0");             // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "rax");
            ctx.emitter.instruction("mov QWORD PTR [rax + 40], 0");             // previous defaults to null
            abi::emit_store_reg_to_symbol(ctx.emitter, "rax", "_exc_value", 0);   // publish the active exception object
            ctx.emitter.instruction("mov rsp, rbp");                            // release helper frame before throwing
            ctx.emitter.instruction("pop rbp");                                 // restore caller frame pointer before throwing
            ctx.emitter.instruction("jmp __rt_throw_current");                  // enter the standard exception unwinder
        }
    }
}

/// Emits a no-handler fast path that preserves the specific typed static-property fatal text.
fn emit_uninitialized_static_property_uncaught_fatal_if_no_handler(
    ctx: &mut FunctionContext<'_>,
    fatal_label: &str,
    fatal_len: usize,
) {
    let throw_label = ctx.next_label("typed_static_property_throw");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_exc_handler_top", 0);
            ctx.emitter.instruction(&format!("cbnz x9, {}", throw_label));      // keep typed static-property errors catchable when a handler is active
            abi::emit_symbol_address(ctx.emitter, "x1", fatal_label);          // load the specific uninitialized static-property fatal text
            ctx.emitter.instruction(&format!("mov x2, #{}", fatal_len));        // pass the fatal diagnostic byte length to write()
            ctx.emitter.instruction("mov x0, #2");                              // select stderr for the uninitialized static-property fatal
            ctx.emitter.syscall(4);
            abi::emit_exit(ctx.emitter, 1);
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("test r10, r10");                           // is there an active handler that can catch the Error?
            ctx.emitter.instruction(&format!("jne {}", throw_label));           // keep typed static-property errors catchable when a handler is active
            abi::emit_symbol_address(ctx.emitter, "rsi", fatal_label);          // load the specific uninitialized static-property fatal text
            ctx.emitter.instruction(&format!("mov edx, {}", fatal_len));        // pass the fatal diagnostic byte length to write()
            ctx.emitter.instruction("mov edi, 2");                              // select stderr for the uninitialized static-property fatal
            ctx.emitter.instruction("mov eax, 1");                              // select Linux write syscall
            ctx.emitter.instruction("syscall");                                 // write the specific uninitialized static-property fatal diagnostic
            abi::emit_exit(ctx.emitter, 1);
        }
    }
    ctx.emitter.label(&throw_label);
}

/// Emits the weak-mode type guard for storing a boxed `mixed`/`union` value into a declared
/// `string` static property.
///
/// Scalars (int/float/bool/string) pass through to the ordinary conversion; an object needs a
/// reachable `__toString` (native table, or the eval bridge for eval-declared classes); every
/// other tag throws the same `TypeError` an instance typed property throws, instead of being
/// silently stringified by `__rt_mixed_cast_string` (#3265).
fn emit_static_string_property_mixed_guard(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    slot: &StaticPropertySlot,
) -> Result<()> {
    use super::objects::{OBJECT_TAG, RUNTIME_TAGS};
    let accept_label = ctx.next_label("static_str_mixed_accept");
    let object_label = ctx.next_label("static_str_mixed_object");
    let reject_object_label = ctx.next_label("static_str_mixed_reject_object");
    let unknown_label = ctx.next_label("static_str_mixed_reject_unknown");
    let type_suffix = format!(
        " to property {}::${} of type string",
        slot.declaring_class, slot.property
    );
    load_value_to_first_int_arg(ctx, value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let tag_reg = abi::int_result_reg(ctx.emitter);
    let payload_reg = crate::codegen_support::mixed_unbox_payload_reg(ctx.emitter.target);
    let mut tag_reject_labels: Vec<(u8, &str, String)> = Vec::new();
    for (tag, name) in RUNTIME_TAGS.iter() {
        match *tag {
            0 | 1 | 2 | 3 => {
                super::enums::emit_mixed_tag_branch(ctx, tag_reg, i64::from(*tag), &accept_label);
            }
            OBJECT_TAG => {
                super::enums::emit_mixed_tag_branch(ctx, tag_reg, i64::from(*tag), &object_label);
            }
            _ => {
                let label = ctx.next_label(&format!("static_str_mixed_reject_{}", name));
                tag_reject_labels.push((*tag, name, label));
                super::enums::emit_mixed_tag_branch(ctx, tag_reg, i64::from(*tag), &tag_reject_labels.last().unwrap().2);
            }
        }
    }
    abi::emit_jump(ctx.emitter, &unknown_label);

    // Object arm: accept when the class publishes a concrete or inherited __toString.
    ctx.emitter.label(&object_label);
    if ctx.module.required_runtime_features.eval_bridge {
        abi::emit_push_reg_pair(ctx.emitter, payload_reg, tag_reg);
        abi::emit_eval_object_has_to_string(ctx.emitter, payload_reg);
        let probe_reg = abi::int_result_reg(ctx.emitter);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz {}, {}", probe_reg, accept_label));
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {}, {}", probe_reg, probe_reg));
                ctx.emitter.instruction(&format!("jnz {}", accept_label));
            }
        }
        abi::emit_pop_reg_pair(ctx.emitter, payload_reg, tag_reg);
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x11, [{}]", payload_reg)); // dense runtime class id
            ctx.emitter.instruction(&format!("tbnz x11, #63, {}", reject_object_label));
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_class_tostring_count", 0);
            ctx.emitter.instruction("cmp x11, x10");
            ctx.emitter.instruction(&format!("b.hs {}", reject_object_label));
            abi::emit_symbol_address(ctx.emitter, "x10", "_class_tostring_ptrs");
            ctx.emitter.instruction("ldr x10, [x10, x11, lsl #3]");
            ctx.emitter.instruction(&format!("cbz x10, {}", reject_object_label));
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov r8, QWORD PTR [{}]", payload_reg));
            ctx.emitter.instruction("test r8, r8");
            ctx.emitter.instruction(&format!("js {}", reject_object_label));
            ctx.emitter.instruction("cmp r8, QWORD PTR [rip + _class_tostring_count]");
            ctx.emitter.instruction(&format!("jae {}", reject_object_label));
            ctx.emitter.instruction("lea r10, [rip + _class_tostring_ptrs]");
            ctx.emitter.instruction("mov r10, QWORD PTR [r10 + r8 * 8]");
            ctx.emitter.instruction("test r10, r10");
            ctx.emitter.instruction(&format!("jz {}", reject_object_label));
        }
    }
    abi::emit_jump(ctx.emitter, &accept_label);

    // Reject arms. Objects name their runtime class; other tags use their PHP type name.
    ctx.emitter.label(&reject_object_label);
    abi::emit_reg_move(ctx.emitter, abi::int_result_reg(ctx.emitter), payload_reg);
    super::runtime_class_messages::emit_runtime_class_type_error(
        ctx,
        "object",
        "Cannot assign ",
        &type_suffix,
    );
    for (_tag, name, label) in &tag_reject_labels {
        ctx.emitter.label(label);
        super::exceptions::emit_type_error(
            ctx,
            &format!("Cannot assign {} to property {}::${} of type string", name, slot.declaring_class, slot.property),
        );
    }
    ctx.emitter.label(&unknown_label);
    super::exceptions::emit_type_error(
        ctx,
        &format!("Cannot assign value{}", type_suffix),
    );
    ctx.emitter.label(&accept_label);
    Ok(())
}
