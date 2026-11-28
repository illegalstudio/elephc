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
use crate::names::{label_fragment, static_property_symbol};
use crate::parser::ast::Visibility;
use crate::types::{ClassInfo, PhpType};

use super::super::context::FunctionContext;
use super::objects::property_compatibility::{
    can_convert_indexed_array_to_assoc_property, can_store_assoc_array_as_mixed_property,
};
use super::{
    builtins, emit_loaded_assoc_array_to_mixed, expect_data, expect_operand, load_value_to_first_int_arg, objects, property_values,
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
    if emit_static_property_access_error(ctx, inst)? {
        return Ok(());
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
    if emit_static_property_access_error(ctx, inst)? {
        return Ok(());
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
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, result_reg, &slot.symbol);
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
    // A receiver this body cannot resolve is not an eval class: it is `self::$x` in a closure
    // variant bound to NO class scope (`Closure::bind($fn, null, null)` at a site whose closure is
    // not traced plans one for every rebindable closure). php raises `Error: Cannot access "self"
    // when no class scope is active` only if the access runs, which is what
    // `emit_static_property_access_error` emits. Propagating the resolution error here refused the
    // whole program instead: Symfony's `Router` closures (`unset(self::$cache[...])`) stopped a
    // `--web` build with preload.
    let Ok(receiver) = resolve_static_property_receiver(ctx, receiver, inst) else {
        return Ok(None);
    };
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
    if emit_static_property_access_error(ctx, inst)? {
        return Ok(());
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
    load_static_property_store_value_to_result(ctx, value, &slot.php_type, !release_previous)?;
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

/// Lowers a runtime-named static-property read through a candidate compare chain.
pub(super) fn lower_load_dynamic_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let result_ty = inst.result_php_type.codegen_repr();
    dispatch_dynamic_static_property(ctx, inst, |ctx, slot| {
        if result_ty != PhpType::Mixed && slot.php_type.codegen_repr() != result_ty {
            return Err(CodegenIrError::unsupported(format!(
                "{} with candidate {}::${} PHP type {:?} and result PHP type {:?}",
                inst.op.name(),
                slot.declaring_class,
                slot.property,
                slot.php_type,
                inst.result_php_type
            )));
        }
        emit_direct_load_static_property_result(ctx, slot);
        if result_ty == PhpType::Mixed && slot.php_type.codegen_repr() != PhpType::Mixed {
            emit_box_current_value_as_mixed(ctx.emitter, &slot.php_type.codegen_repr());
        }
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Lowers a runtime-named static-property write through a candidate compare chain.
pub(super) fn lower_store_dynamic_static_property(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let value = expect_operand(inst, 1)?;
    let value_ty = ctx.value_php_type(value)?;
    let release_previous = !value_is_same_dynamic_static_property_load(ctx, value, inst)?;
    let class_name = resolve_static_property_receiver(
        ctx,
        static_property_label(ctx, inst)?.trim_start_matches('\\'),
        inst,
    )?;
    dispatch_dynamic_static_property(ctx, inst, |ctx, slot| {
        if ensure_static_property_value_supported(slot, &value_ty, inst).is_err() {
            emit_dynamic_static_property_type_mismatch_fatal(ctx, &class_name, &slot.property);
            return Ok(());
        }
        load_static_property_store_value_to_result(ctx, value, &slot.php_type, !release_previous)?;
        // A runtime-named store has no frame slot recorded for an in-flight owner to move through.
        emit_direct_store_static_property_result(ctx, inst, slot, release_previous, None)?;
        Ok(())
    })
}

/// Emits a PHP fatal for a runtime-selected static property incompatible with the value.
fn emit_dynamic_static_property_type_mismatch_fatal(
    ctx: &mut FunctionContext<'_>,
    class_name: &str,
    property: &str,
) {
    let message = format!(
        "Fatal error: Cannot assign incompatible value to static property {}::${}\n",
        class_name, property
    );
    let (message_label, message_len) = ctx.data.add_string(message.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #2");
            abi::emit_symbol_address(ctx.emitter, "x1", &message_label);
            ctx.emitter
                .instruction(&format!("mov x2, #{}", message_len));
            ctx.emitter.syscall(4);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rsi", &message_label);
            ctx.emitter
                .instruction(&format!("mov edx, {}", message_len));
            ctx.emitter.instruction("mov edi, 2");
            ctx.emitter.instruction("mov eax, 1");
            ctx.emitter.instruction("syscall");
        }
    }
    abi::emit_exit(ctx.emitter, 1);
}

/// Emits the shared runtime-name dispatch scaffolding for static-property reads and writes.
fn dispatch_dynamic_static_property<F>(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    mut per_slot: F,
) -> Result<()>
where
    F: FnMut(&mut FunctionContext<'_>, &StaticPropertySlot) -> Result<()>,
{
    let name_value = expect_operand(inst, 0)?;
    ensure_runtime_dynamic_static_property_name(ctx, name_value, inst)?;
    let raw_class = static_property_label(ctx, inst)?
        .trim_start_matches('\\')
        .to_string();
    let late_bound = raw_class == "static";
    let class_name = resolve_static_property_receiver(ctx, &raw_class, inst)?;
    let slots = dynamic_static_property_candidates(ctx, &class_name, inst)?;
    if slots.is_empty() {
        return Err(CodegenIrError::unsupported(format!(
            "{} on class {} with no static property",
            inst.op.name(),
            class_name
        )));
    }
    for slot in &slots {
        ensure_static_property_type_supported(&slot.php_type, inst)?;
    }

    let match_labels = slots
        .iter()
        .map(|slot| ctx.next_label(&format!("dyn_static_prop_{}", label_fragment(&slot.property))))
        .collect::<Vec<_>>();
    let miss_label = ctx.next_label("dyn_static_prop_miss");
    let done_label = ctx.next_label("dyn_static_prop_done");
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    ctx.load_string_value_to_regs(name_value, ptr_reg, len_reg)?;
    abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);

    for (slot, label) in slots.iter().zip(&match_labels) {
        emit_branch_if_dynamic_static_name_matches(ctx, &slot.property, label);
    }
    abi::emit_jump(ctx.emitter, &miss_label);

    for (slot, label) in slots.iter().zip(&match_labels) {
        ctx.emitter.label(label);
        // A name php resolves to a private or protected static property outside its scope is a
        // catchable `Error`, exactly as the direct `C::$name` path refuses at compile time.
        let visibility = ctx
            .module
            .class_infos
            .get(&slot.declaring_class)
            .and_then(|info| info.static_property_visibilities.get(&slot.property))
            .cloned()
            .unwrap_or(Visibility::Public);
        if !static_property_is_visible(ctx, &slot.declaring_class, &visibility) {
            let word = if visibility == Visibility::Private { "private" } else { "protected" };
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            super::exceptions::emit_error(
                ctx,
                &format!("Cannot access {word} property {class_name}::${}", slot.property),
            );
            continue;
        }
        let branches = dynamic_static_property_branches(
            ctx,
            late_bound,
            &slot.property,
            &slot.declaring_class,
        );
        let class_id_reg = class_id_work_reg(ctx.emitter);
        if !branches.is_empty() && emit_called_class_id_to_reg(ctx, class_id_reg)? {
            // `static::$$name`: a descendant that redeclares the property owns its own slot, so
            // the called class picks the slot before the shared per-slot emission runs.
            let slot_done = ctx.next_label("dyn_static_prop_slot_done");
            let mut targets = Vec::new();
            for branch in &branches {
                let target = ctx.next_label("dyn_static_prop_late");
                emit_branch_if_class_id_matches(ctx, class_id_reg, branch.class_id, &target);
                targets.push((target, branch));
            }
            per_slot(ctx, slot)?;
            abi::emit_jump(ctx.emitter, &slot_done);
            for (target, branch) in targets {
                ctx.emitter.label(&target);
                if branch.private_inaccessible {
                    emit_private_static_property_access_fatal(ctx);
                    continue;
                }
                let branch_slot = branch_static_property_slot(ctx, slot, branch);
                per_slot(ctx, &branch_slot)?;
                abi::emit_jump(ctx.emitter, &slot_done);
            }
            ctx.emitter.label(&slot_done);
        } else {
            per_slot(ctx, slot)?;
        }
        abi::emit_release_temporary_stack(ctx.emitter, 16);
        abi::emit_jump(ctx.emitter, &done_label);
    }

    ctx.emitter.label(&miss_label);
    emit_undeclared_dynamic_static_property_error(ctx, &class_name);
    ctx.emitter.label(&done_label);
    Ok(())
}

/// Emits a string-equality branch against one declared static-property name.
fn emit_branch_if_dynamic_static_name_matches(
    ctx: &mut FunctionContext<'_>,
    property: &str,
    target_label: &str,
) {
    let (label, len) = ctx.data.add_string(property.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", 8);
            abi::emit_symbol_address(ctx.emitter, "x3", &label);
            abi::emit_load_int_immediate(ctx.emitter, "x4", len as i64);
            ctx.emitter.instruction("bl __rt_str_eq");
            ctx.emitter
                .instruction(&format!("cbnz x0, {}", target_label));
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
            abi::emit_symbol_address(ctx.emitter, "rdx", &label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", len as i64);
            ctx.emitter.instruction("call __rt_str_eq");
            ctx.emitter.instruction("test rax, rax");
            ctx.emitter
                .instruction(&format!("jne {}", target_label));
        }
    }
}

/// Detects an in-place dynamic static-property array write-back.
fn value_is_same_dynamic_static_property_load(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    inst: &Instruction,
) -> Result<bool> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst: def_inst, .. } = value_ref.def else {
        return Ok(false);
    };
    let Some(def) = ctx.function.instruction(def_inst) else {
        return Err(CodegenIrError::missing_entry(
            "instruction",
            def_inst.as_raw(),
        ));
    };
    if def.op != crate::ir::Op::LoadDynamicStaticProperty {
        return Ok(false);
    }
    // Same class AND same runtime name operand: `C::$$a = C::$$b` loads a DIFFERENT slot than it
    // stores, so it is an ordinary store, not an in-place write-back.
    Ok(static_property_label(ctx, def)? == static_property_label(ctx, inst)?
        && expect_operand(def, 0)? == expect_operand(inst, 0)?)
}

/// Validates the materialized runtime property-name operand.
fn ensure_runtime_dynamic_static_property_name(
    ctx: &FunctionContext<'_>,
    name_value: ValueId,
    inst: &Instruction,
) -> Result<()> {
    let name_ty = ctx.value_php_type(name_value)?;
    if name_ty == PhpType::Str {
        Ok(())
    } else {
        Err(CodegenIrError::unsupported(format!(
            "{} with runtime property name PHP type {:?}",
            inst.op.name(),
            name_ty
        )))
    }
}

/// Builds one symbol-backed candidate for each static property visible on the receiver class.
fn dynamic_static_property_candidates(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    inst: &Instruction,
) -> Result<Vec<StaticPropertySlot>> {
    let class_info = ctx.module.class_infos.get(class_name).ok_or_else(|| {
        CodegenIrError::unsupported(format!(
            "{} for unknown class {}",
            inst.op.name(),
            class_name
        ))
    })?;
    let mut slots = Vec::new();
    for (property, php_type) in &class_info.static_properties {
        let declaring_class = class_info
            .static_property_declaring_classes
            .get(property)
            .map(String::as_str)
            .unwrap_or(class_name);
        let is_declared = ctx
            .module
            .class_infos
            .get(declaring_class)
            .is_some_and(|info| info.declared_static_properties.contains(property));
        slots.push(StaticPropertySlot {
            declaring_class: declaring_class.to_string(),
            property: property.clone(),
            php_type: php_type.clone(),
            symbol: static_property_symbol(declaring_class, property),
            is_declared,
            late_bound: false,
            branches: Vec::new(),
        });
    }
    Ok(slots)
}

/// Throws the catchable `Error` php raises when no static property matches the runtime name,
/// naming the property from the (ptr, len) pair `dispatch_dynamic_static_property` staged on the
/// temporary stack.
fn emit_undeclared_dynamic_static_property_error(ctx: &mut FunctionContext<'_>, class_name: &str) {
    let prefix = format!("Access to undeclared static property {}::$", class_name);
    let (prefix_label, prefix_len) = ctx.data.add_string(prefix.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", prefix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x3", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x4", 8);
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rax", &prefix_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", prefix_len as i64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 8);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_concat");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    super::exceptions::emit_error_from_string_result(ctx);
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
    // `isset(self::$x[...])` / `unset(...)` / `??` in a closure variant bound to no class scope:
    // php raises the same scope Error as a read, only when the probe runs. An UNDECLARED property
    // is not an error here (`isset` answers false), so only the missing-scope arm applies.
    if emit_missing_class_scope_error(ctx, inst)? {
        return Ok(());
    }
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
    let release_previous = !value_is_same_static_property_load(ctx, value, &slot)?;
    load_static_property_store_value_to_result(ctx, value, &slot.php_type, !release_previous)?;
    let transfer_owner = static_transfer_owner_offset(ctx, inst, &slot, &value_ty)?;
    emit_direct_store_static_property_result(ctx, inst, &slot, release_previous, transfer_owner)?;
    Ok(())
}

/// Checks a declared static object slot before materializing or replacing its old value.
fn guard_static_object_store(
    ctx: &mut FunctionContext<'_>, value: ValueId, slot: &StaticPropertySlot,
) -> Result<()> {
    if slot.is_declared {
        property_values::emit_nonnull_scalar_store_guard(
            ctx, value, &slot.php_type, &static_object_null_message(slot),
        )?;
    }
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
///
/// Container-threading operations preserve the original allocation through operand zero. Tracing
/// them prevents the static store from releasing the very container it is about to republish.
fn value_is_same_static_property_load(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    slot: &StaticPropertySlot,
) -> Result<bool> {
    use crate::ir::Op;
    let mut current = value;
    loop {
        let Some(value_ref) = ctx.function.value(current) else {
            return Err(CodegenIrError::missing_entry("value", current.as_raw()));
        };
        let ValueDef::Instruction { inst, .. } = value_ref.def else {
            return Ok(false);
        };
        let Some(inst_ref) = ctx.function.instruction(inst) else {
            return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
        };
        match inst_ref.op {
            Op::LoadStaticProperty | Op::LoadReflectionStaticProperty => {
                let enforce_visibility = inst_ref.op == Op::LoadStaticProperty;
                return Ok(
                    resolve_static_property_slot(ctx, inst_ref, enforce_visibility)?.symbol
                        == slot.symbol,
                );
            }
            Op::ArrayToHash | Op::HashRefElement | Op::HashBindRefElement | Op::ElemRefCell => {
                let Some(&operand) = inst_ref.operands.first() else {
                    return Ok(false);
                };
                current = operand;
            }
            _ => return Ok(false),
        }
    }
}

/// Throws the `Error` PHP raises for a static property access that can never resolve.
///
/// A closure rebound to another class scope (`Closure::bind($fn, null, Other::class)`) reads
/// `self::$cache` as `Other::$cache`, and a closure bound to no class has no `self` at all. Both
/// are run-time `Error`s in PHP, raised only if the access runs; the compiler plans a body for
/// every scope a bind site can name, so these bodies exist for scopes where the access is
/// invalid and must lower to the throw instead of being refused. Returns true when it emitted one.
fn emit_static_property_access_error(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<bool> {
    let label = static_property_label(ctx, inst)?;
    let (raw_receiver, property) = parse_static_property_label(label)?;
    let raw_receiver = raw_receiver.trim_start_matches('\\');
    let property = property.to_string();
    let message = match raw_receiver {
        "self" | "static" | "parent" if super::current_method_class(ctx).is_err() => {
            format!("Cannot access \"{}\" when no class scope is active", raw_receiver)
        }
        _ => {
            let Ok(receiver) = resolve_static_property_receiver(ctx, raw_receiver, inst) else {
                return Ok(false);
            };
            let Some(class_info) = ctx.module.class_infos.get(receiver.as_str()) else {
                return Ok(false);
            };
            if class_info.static_properties.iter().any(|(name, _)| *name == property) {
                return Ok(false);
            }
            format!("Access to undeclared static property {}::${}", receiver, property)
        }
    };
    super::exceptions::emit_error(ctx, &message);
    Ok(true)
}

/// Throws `Cannot access "self" when no class scope is active` for a `self::`/`static::`/`parent::`
/// static property in a body with no class scope. Returns true when it emitted the throw.
fn emit_missing_class_scope_error(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<bool> {
    let label = static_property_label(ctx, inst)?;
    let (raw_receiver, _) = parse_static_property_label(label)?;
    let raw_receiver = raw_receiver.trim_start_matches('\\');
    if !matches!(raw_receiver, "self" | "static" | "parent") || super::current_method_class(ctx).is_ok() {
        return Ok(false);
    }
    let message = format!("Cannot access \"{raw_receiver}\" when no class scope is active");
    super::exceptions::emit_error(ctx, &message);
    Ok(true)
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
            current == declaring_class
                || is_same_or_descendant(ctx, current, declaring_class)
                || is_same_or_descendant(ctx, declaring_class, current)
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
        | PhpType::Iterable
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
        && matches!(
            value_ty.codegen_repr(),
            PhpType::Mixed | PhpType::TaggedScalar
        )
    {
        return Ok(());
    }
    if is_empty_array_for_array_static_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if can_convert_indexed_array_to_assoc_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if can_store_assoc_array_as_mixed_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if can_coerce_mixed_to_scalar_static_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if property_values::can_unbox_mixed_to_object_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if property_values::can_unbox_mixed_to_array_property(value_ty, &slot.php_type) {
        return Ok(());
    }
    if property_values::can_unbox_mixed_to_callable_property(value_ty, &slot.php_type) {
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
    slot_ty: &PhpType,
    slot_already_owns: bool,
) -> Result<()> {
    let value_ty = ctx.value_php_type(value)?;
    if can_convert_indexed_array_to_assoc_property(&value_ty, slot_ty) {
        let first_arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
        ctx.load_value_to_reg(value, first_arg)?;
        // The conversion produces fresh hash storage and retains refcounted entries, leaving
        // the source SSA array owned by its original cleanup path.
        abi::emit_call_label(ctx.emitter, "__rt_array_to_hash");
        return Ok(());
    }
    if can_store_assoc_array_as_mixed_property(&value_ty, slot_ty) {
        let PhpType::AssocArray {
            key: source_key,
            value: source_value,
        } = ctx.load_value_to_result(value)?.codegen_repr()
        else {
            return Err(CodegenIrError::unsupported(format!(
                "static property associative-array widening from PHP type {:?}",
                value_ty
            )));
        };
        if source_value.codegen_repr() != PhpType::Mixed {
            emit_loaded_assoc_array_to_mixed(ctx);
        } else if slot_already_owns {
            // The value IS the slot's own load, mutated in place and republished: the slot keeps
            // the reference it already holds, so a fresh retain here would never be released.
            return Ok(());
        }
        abi::emit_incref_if_refcounted(
            ctx.emitter,
            &PhpType::AssocArray {
                key: source_key,
                value: Box::new(PhpType::Mixed),
            },
        );
        return Ok(());
    }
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
            PhpType::Callable => {
                property_values::emit_mixed_callable_for_property_store(ctx)
            }
            PhpType::Array(_) | PhpType::AssocArray { .. } => {
                property_values::emit_mixed_array_for_property_store(ctx, slot_ty)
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
    if slot_ty.codegen_repr() == PhpType::Int
        && value_ty.codegen_repr() == PhpType::TaggedScalar
    {
        ctx.load_value_to_result(value)?;
        crate::codegen::sentinels::emit_tagged_scalar_to_int_null_as_zero(ctx.emitter);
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
            crate::codegen_support::throwable_layout::emit_allocate(ctx.emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
            ctx.emitter.instruction("mov x9, #6");                              // heap kind 6 = object instance
            ctx.emitter.instruction("str x9, [x0, #-8]");                       // stamp allocation as a runtime object
            ctx.emitter.instruction("bl __rt_object_handle_acquire");           // bind the new object to its PHP object handle
            abi::emit_symbol_address(ctx.emitter, "x9", "_spl_error_class_id");   // load Error's runtime class id symbol
            ctx.emitter.instruction("ldr x9, [x9]");                            // load Error's runtime class id for this program
            ctx.emitter.instruction("str x9, [x0]");                            // store class id at the object header
            abi::emit_symbol_address(ctx.emitter, "x9", &message_label);          // materialize static Error message pointer
            crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(ctx.emitter, "x0", "x9");                        // store static Error message pointer
            ctx.emitter.instruction(&format!("mov x9, #{}", message_len));      // load Error message length
            crate::codegen_support::throwable_layout::emit_throwable_message_len_store(ctx.emitter, "x0", "x9");                       // store exception message length
            ctx.emitter.instruction("str xzr, [x0, #24]");                      // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "x0");
            ctx.emitter.instruction(&format!("str xzr, [x0, #{}]", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
            abi::emit_symbol_address(ctx.emitter, "x9", "_exc_value");             // materialize the active exception cell
            ctx.emitter.instruction("str x0, [x9]");                            // publish the active exception object
            ctx.emitter.instruction("b __rt_throw_current");                    // enter the standard exception unwinder
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve caller frame pointer for exception allocation
            ctx.emitter.instruction("mov rbp, rsp");                            // establish aligned helper frame
            ctx.emitter.instruction("sub rsp, 16");                             // keep the nested heap allocation call 16-byte aligned
            crate::codegen_support::throwable_layout::emit_allocate(ctx.emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
            ctx.emitter.instruction(
                &format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))
            );
            ctx.emitter.instruction("mov QWORD PTR [rax - 8], r10");            // stamp allocation as a runtime object
            ctx.emitter.instruction("call __rt_object_handle_acquire");         // bind the new object to its PHP object handle
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_spl_error_class_id", 0); // load Error's runtime class id for this program
            ctx.emitter.instruction("mov QWORD PTR [rax], r10");                // store class id at the object header
            abi::emit_symbol_address(ctx.emitter, "r10", &message_label);          // materialize static Error message pointer
            crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(ctx.emitter, "rax", "r10");            // store static Error message pointer
            ctx.emitter.instruction(                                            // store Error message length
                &format!("mov QWORD PTR [rax + 16], {}", message_len)
            );
            ctx.emitter.instruction("mov QWORD PTR [rax + 24], 0");             // exception code defaults to zero
            crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(ctx.emitter, "rax");
            ctx.emitter.instruction(&format!("mov QWORD PTR [rax + {}], 0", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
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
