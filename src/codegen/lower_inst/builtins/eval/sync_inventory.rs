//! Purpose:
//! Discovers locals and globals eligible for eval scope synchronization.
//!
//! Called from:
//! - The eval lowering facade and sibling eval support modules.
//!
//! Key details:
//! - Only storage types that safely round-trip through Mixed are selected.
//! - Compiler-generated frame and parser temporaries are excluded here, which is the single
//!   choke point both the pre-eval FLUSH and the post-eval RELOAD read. Leaking one of them
//!   would publish `__elephc_func_args#gen` into the eval scope, let `get_defined_vars()`
//!   inside the fragment report it as a PHP variable, and let an eval assignment to that name
//!   be written back over the frame's hidden argument collector or its actual-argument count.

use super::*;

/// Collects PHP-visible locals that the current conservative scope sync can round-trip.
pub(super) fn eval_sync_locals(ctx: &FunctionContext<'_>) -> Vec<EvalSyncLocal> {
    eval_sync_function_locals(ctx.function)
        .into_iter()
        .filter(|local| !local_uses_eval_global_sync(ctx, Some(&local.name)))
        .collect()
}

/// Maps PHP parameter names to their active COW shadows, never exposing incoming ABI duplicates.
fn eval_sync_function_locals(function: &Function) -> Vec<EvalSyncLocal> {
    let shadows = function.locals.iter()
        .filter(|local| local.kind == LocalKind::PhpLocal)
        .filter_map(|local| local.name.as_deref()?.strip_suffix("#cow"))
        .collect::<BTreeSet<_>>();
    function.locals.iter()
        .filter(|local| local.kind == LocalKind::PhpLocal)
        .filter_map(|local| {
            let stored_name = local.name.as_deref()?;
            // `privatize_container_param` leaves the ABI slot in place and redirects PHP reads
            // and writes to `name#cow`. Eval must use that same binding under the PHP name.
            let name = if let Some(name) = stored_name.strip_suffix("#cow") {
                name
            } else if shadows.contains(stored_name) {
                return None;
            } else {
                stored_name
            };
            // The marker survives the `#cow` strip above, so a privatized hidden local is
            // caught here too.
            if crate::names::is_generated_local_name(name) {
                return None;
            }
            let ty = local.php_type.codegen_repr();
            eval_sync_type_supported(&ty).then_some(EvalSyncLocal {
                name: name.to_string(), slot: local.id, ty,
            })
        }).collect()
}

/// Keeps only eval-sync locals whose PHP name appears in `names`.
pub(super) fn filter_eval_sync_locals_by_name(
    locals: Vec<EvalSyncLocal>,
    names: &BTreeSet<String>,
) -> Vec<EvalSyncLocal> {
    locals
        .into_iter()
        .filter(|local| names.contains(&local.name))
        .collect()
}

/// Returns true when a local name is backed by program-global storage during eval.
pub(super) fn local_uses_eval_global_sync(ctx: &FunctionContext<'_>, name: Option<&str>) -> bool {
    name.is_some_and(|name| main_name_uses_eval_global_scope(ctx, name))
}

/// Returns true when a main-scope name has actual EIR global storage to synchronize.
pub(super) fn main_name_uses_eval_global_scope(ctx: &FunctionContext<'_>, name: &str) -> bool {
    ctx.is_main && eval_sync_global_type(ctx, name).is_some()
}

/// Collects caller-scope `global` aliases that eval fragments inherit by name.
pub(super) fn eval_global_aliases(ctx: &FunctionContext<'_>) -> Vec<EvalGlobalAlias> {
    ctx.function
        .locals
        .iter()
        .filter(|local| local.kind == LocalKind::GlobalAlias)
        .filter_map(|local| {
            let name = local.name.clone()?;
            Some(EvalGlobalAlias {
                global_name: name.clone(),
                name,
            })
        })
        .collect()
}

/// Collects program globals that can be boxed into the eval global scope.
pub(super) fn eval_sync_globals(ctx: &FunctionContext<'_>) -> Vec<EvalSyncGlobal> {
    let mut globals = ctx
        .module
        .data
        .global_names
        .iter()
        .filter_map(|name| {
            let ty = eval_sync_global_type(ctx, name)?;
            eval_sync_global_type_supported(&ty).then_some(EvalSyncGlobal {
                name: name.clone(),
                ty,
            })
        })
        .collect::<Vec<_>>();
    // Process globals share ordinary global Mixed storage, including their entry-point initializers.
    let main_scope_locals = eval_sync_locals(ctx);
    push_eval_process_superglobal(&mut globals, &main_scope_locals, "argc", PhpType::Mixed);
    push_eval_process_superglobal(&mut globals, &main_scope_locals, "argv", PhpType::Mixed);
    globals
}

/// Keeps only eval-sync globals whose PHP name appears in `names`.
pub(super) fn filter_eval_sync_globals_by_name(
    globals: Vec<EvalSyncGlobal>,
    names: &BTreeSet<String>,
) -> Vec<EvalSyncGlobal> {
    globals
        .into_iter()
        .filter(|global| names.contains(&global.name))
        .collect()
}

/// Adds a process superglobal unless the effective main scope already synchronizes it.
pub(super) fn push_eval_process_superglobal(
    globals: &mut Vec<EvalSyncGlobal>,
    main_scope_locals: &[EvalSyncLocal],
    name: &str,
    ty: PhpType,
) {
    if globals.iter().any(|global| global.name == name)
        || main_scope_locals.iter().any(|local| local.name == name)
    {
        return;
    }
    globals.push(EvalSyncGlobal {
        name: name.to_string(),
        ty,
    });
}

/// Returns one unambiguous codegen type used for a program global, if available.
pub(super) fn eval_sync_global_type(ctx: &FunctionContext<'_>, name: &str) -> Option<PhpType> {
    // The cell of a `define()`d constant is not a PHP variable.
    if crate::names::define_value_global_constant(name).is_some() {
        return None;
    }
    let is_typed_superglobal = ctx.module.web && crate::superglobals::is_hash_superglobal(name);
    let mut inferred = None;
    for function in ctx
        .module
        .functions
        .iter()
        .chain(ctx.module.closures.iter())
    {
        for inst in &function.instructions {
            if global_instruction_name(ctx, inst) != Some(name) {
                continue;
            }
            // Only real global storage instructions make a name a program
            // global; eval scope ops reference names through the same data
            // pool without any global storage behind them.
            if !matches!(inst.op, Op::LoadGlobal | Op::LoadGlobalRefCell | Op::StoreGlobal) {
                continue;
            }
            if !is_typed_superglobal {
                // Regular globals always hold one boxed Mixed word (see
                // `lower_store_global`); store operands carry narrower source
                // types, so per-instruction inference would reject globals
                // written as scalars and read back as Mixed after a barrier.
                return Some(PhpType::Mixed);
            }
            let candidate = if inst.op == Op::LoadGlobalRefCell {
                // A reference borrows the symbol itself, whose payload keeps the fixed type.
                crate::superglobals::superglobal_type()
            } else {
                global_instruction_value_type(function, inst)?
            };
            let candidate = candidate.codegen_repr();
            if !eval_sync_global_type_supported(&candidate) {
                return None;
            }
            match &inferred {
                Some(existing) if existing != &candidate => return None,
                Some(_) => {}
                None => inferred = Some(candidate),
            }
        }
    }
    inferred
}

/// Returns the global name referenced by a load/store-global instruction.
pub(super) fn global_instruction_name<'a>(
    ctx: &'a FunctionContext<'_>,
    inst: &Instruction,
) -> Option<&'a str> {
    let Some(Immediate::GlobalName(data)) = inst.immediate else {
        return None;
    };
    ctx.module
        .data
        .global_names
        .get(data.as_raw() as usize)
        .map(String::as_str)
}

/// Returns the value type carried by a global load or store instruction.
pub(super) fn global_instruction_value_type(function: &Function, inst: &Instruction) -> Option<PhpType> {
    match inst.op {
        Op::LoadGlobalRefCell => Some(PhpType::Mixed),
        Op::LoadGlobal => {
            let result = inst.result?;
            function.value(result).map(|value| value.php_type.clone())
        }
        Op::StoreGlobal => {
            let value = *inst.operands.first()?;
            function.value(value).map(|value| value.php_type.clone())
        }
        _ => None,
    }
}

/// Returns true when a global type can round-trip through eval global scope sync.
pub(super) fn eval_sync_global_type_supported(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Int
            | PhpType::Bool
            | PhpType::Float
            | PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Mixed
            | PhpType::Union(_)
    )
}

/// Returns true when a local type can be boxed to Mixed and restored from Mixed after eval.
pub(super) fn eval_sync_type_supported(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Int
            | PhpType::TaggedScalar
            | PhpType::Bool
            | PhpType::Float
            | PhpType::Str
            | PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Object(_)
            | PhpType::Mixed
            | PhpType::Union(_)
    )
}

/// Flushes visible native locals into the materialized eval scope before executing eval.
pub(super) fn flush_eval_scope_locals(ctx: &mut FunctionContext<'_>, locals: &[EvalSyncLocal]) -> Result<()> {
    flush_eval_scope_locals_with_mask(ctx, locals, None)
}

/// Flushes only dynamic-eval locals selected by the parsed fragment's access mask.
pub(super) fn flush_dynamic_eval_scope_locals(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
) -> Result<()> {
    flush_eval_scope_locals_with_mask(ctx, locals, Some(EVAL_SCOPE_ACCESS_MASK_OFFSET))
}

/// Flushes visible native locals, optionally guarding each name through a runtime mask.
fn flush_eval_scope_locals_with_mask(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
    access_mask_offset: Option<usize>,
) -> Result<()> {
    for local in locals {
        let skip = access_mask_offset.map(|offset| {
            let skip = ctx.next_label("eval_scope_flush_unaccessed");
            (offset, skip)
        });
        if let Some((offset, skip)) = &skip {
            emit_branch_if_eval_name_unaccessed(ctx.emitter, &local.name, *offset, skip);
        }
        ctx.load_eval_local_snapshot_to_mixed(local.slot)?;
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, result_reg, EVAL_TEMP_CELL_OFFSET);
        emit_eval_scope_set(ctx, local, EVAL_SCOPE_FLAG_OWNED | EVAL_SCOPE_FLAG_NATIVE_SNAPSHOT);
        emit_eval_native_local_type(ctx, local);
        if let Some((_, skip)) = skip {
            ctx.emitter.label(&skip);
        }
    }
    Ok(())
}

/// Tells eval which synchronized locals are references to typed properties, so it checks and
/// converts its own writes to them like PHP does. Requires the eval context of a dynamic fragment.
pub(super) fn bind_eval_native_property_references(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
) -> Result<()> {
    for local in locals {
        if !ctx.local_slot_ever_stores_ref_cell_pointer(local.slot) {
            continue;
        }
        let done = ctx.next_label("eval_native_property_reference_done");
        let result = abi::int_result_reg(ctx.emitter);
        if let Some(state) = ctx.ref_cell_state_offset(local.slot) {
            abi::load_at_offset(ctx.emitter, result, state);
            abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
        }
        let offset = ctx.local_offset(local.slot)?;
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), offset);
        abi::emit_call_label(ctx.emitter, "__rt_property_reference_suffix");
        let (suffix, suffix_len) = match ctx.emitter.target.arch {
            Arch::AArch64 => ("x0", "x1"),
            Arch::X86_64 => ("rax", "rdx"),
        };
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), suffix_len);
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), suffix);
        let (name, name_len) = ctx.data.add_string(local.name.as_bytes());
        load_eval_context_to_arg(ctx, 0);
        load_eval_scope_to_arg(ctx, 1);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), &name);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 5), name_len as i64);
        let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_property_reference_v1");
        abi::emit_call_label(ctx.emitter, &symbol);
        emit_eval_status_check(ctx);
        // The cell lets eval drop the contract once no property holds it any more.
        load_eval_scope_to_arg(ctx, 0);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), &name);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), name_len as i64);
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), offset);
        let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_property_cell_v1");
        abi::emit_call_label(ctx.emitter, &symbol);
        emit_eval_status_check(ctx);
        ctx.emitter.label(&done);
    }
    Ok(())
}

/// Rejects invalid object-reference assignments inside eval, before a surrounding catch executes.
fn emit_eval_native_local_type(ctx: &mut FunctionContext<'_>, local: &EvalSyncLocal) {
    let expected = match &local.ty {
        PhpType::Object(class) if !class.is_empty() => class.as_str(),
        PhpType::Object(_) => "object",
        _ => "",
    };
    let (name, name_len) = ctx.data.add_string(local.name.as_bytes());
    let (ty, ty_len) = ctx.data.add_string(expected.as_bytes());
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), &name);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), name_len as i64);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), &ty);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), ty_len as i64);
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_type_v1");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
}

/// Tells eval which reference cell each synchronized reference variable reads, so that variables
/// bound together with `=&` stay bound inside the fragment.
pub(super) fn bind_eval_native_local_aliases(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
) -> Result<()> {
    let references: Vec<&EvalSyncLocal> = locals.iter()
        .filter(|local| ctx.local_slot_ever_stores_ref_cell_pointer(local.slot))
        .collect();
    if references.len() < 2 {
        return Ok(());
    }
    for local in references {
        let done = ctx.next_label("eval_native_local_alias_done");
        emit_branch_if_eval_name_unaccessed(ctx.emitter, &local.name, EVAL_SCOPE_ACCESS_MASK_OFFSET, &done);
        if let Some(state) = ctx.ref_cell_state_offset(local.slot) {
            let result = abi::int_result_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, result, state);
            abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
        }
        let offset = ctx.local_offset(local.slot)?;
        load_eval_scope_to_arg(ctx, 0);
        emit_eval_native_owner_name(ctx, &local.name);
        abi::load_at_offset(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), offset);
        let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_alias_v1");
        abi::emit_call_label(ctx.emitter, &symbol);
        emit_eval_status_check(ctx);
        ctx.emitter.label(&done);
    }
    Ok(())
}

/// Links each reference variable that points into the storage of one of the function's `global`
/// names to that global, so the fragment sees one variable.
pub(super) fn link_eval_native_global_references(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
    aliases: &[EvalGlobalAlias],
) -> Result<()> {
    for local in locals {
        if !ctx.local_slot_ever_stores_ref_cell_pointer(local.slot) {
            continue;
        }
        for alias in aliases {
            let done = ctx.next_label("eval_native_global_link_done");
            emit_branch_if_eval_name_unaccessed(ctx.emitter, &local.name, EVAL_SCOPE_ACCESS_MASK_OFFSET, &done);
            let result = abi::int_result_reg(ctx.emitter);
            if let Some(state) = ctx.ref_cell_state_offset(local.slot) {
                abi::load_at_offset(ctx.emitter, result, state);
                abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
            }
            let symbol = ir_global_symbol(&alias.global_name);
            ctx.data.add_comm(symbol.clone(), 8);
            let offset = ctx.local_offset(local.slot)?;
            let scratch = abi::secondary_scratch_reg(ctx.emitter);
            abi::load_at_offset(ctx.emitter, result, offset);
            abi::emit_symbol_address(ctx.emitter, scratch, &symbol);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    ctx.emitter.instruction(&format!("cmp {result}, {scratch}"));   // does the reference point into this global's storage
                    ctx.emitter.instruction(&format!("b.ne {done}"));               // other references stay ordinary entries
                }
                Arch::X86_64 => {
                    ctx.emitter.instruction(&format!("cmp {result}, {scratch}"));   // does the reference point into this global's storage
                    ctx.emitter.instruction(&format!("jne {done}"));                // other references stay ordinary entries
                }
            }
            load_eval_scope_to_arg(ctx, 0);
            emit_eval_native_owner_name(ctx, &local.name);
            let (label, len) = ctx.data.add_string(alias.global_name.as_bytes());
            abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), &label);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), len as i64);
            let link = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_global_link_v1");
            abi::emit_call_label(ctx.emitter, &link);
            emit_eval_status_check(ctx);
            ctx.emitter.label(&done);
        }
    }
    Ok(())
}

/// Ends the global links before generated code reloads the scope.
pub(super) fn unlink_eval_native_global_references(ctx: &mut FunctionContext<'_>) {
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_global_unlink_v1");
    load_eval_global_scope_to_arg(ctx, 1);
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, &symbol);
}

/// Drops the alias entries `bind_eval_native_local_aliases` created, after the reload.
pub(super) fn release_eval_native_local_aliases(ctx: &mut FunctionContext<'_>) {
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_aliases_release_v1");
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, &symbol);
}

/// Tells eval which boxed native slots still hold the flushed values, so that `unset()` or an
/// overwrite inside the fragment drops the last reference at once, as PHP does.
pub(super) fn register_eval_native_owners(
    ctx: &mut FunctionContext<'_>,
    locals: &[EvalSyncLocal],
    globals: &[EvalSyncGlobal],
) -> Result<()> {
    for local in locals {
        let attached = ctx.local_slot_ever_stores_ref_cell_pointer(local.slot);
        let payload = if attached { ctx.ref_cell_payload_type(local.slot)? } else { local.ty.clone() };
        if !matches!(payload.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
            continue;
        }
        let skip = ctx.next_label("eval_native_owner_unaccessed");
        emit_branch_if_eval_name_unaccessed(ctx.emitter, &local.name, EVAL_SCOPE_ACCESS_MASK_OFFSET, &skip);
        let offset = ctx.local_offset(local.slot)?;
        let slot_arg = abi::int_arg_reg_name(ctx.emitter.target, 3);
        if attached {
            // A reference variable's value lives in its cell; an unattached one is still raw.
            let ready = ctx.next_label("eval_native_owner_slot_ready");
            if let Some(state) = ctx.ref_cell_state_offset(local.slot) {
                let raw = ctx.next_label("eval_native_owner_raw_slot");
                let result = abi::int_result_reg(ctx.emitter);
                abi::load_at_offset(ctx.emitter, result, state);
                abi::emit_branch_if_int_result_zero(ctx.emitter, &raw);
                abi::load_at_offset(ctx.emitter, slot_arg, offset);
                abi::emit_jump(ctx.emitter, &ready);
                ctx.emitter.label(&raw);
                abi::emit_frame_slot_address(ctx.emitter, slot_arg, offset);
            } else {
                abi::load_at_offset(ctx.emitter, slot_arg, offset);
            }
            ctx.emitter.label(&ready);
            // Park the slot while the scope and name arguments load over the same registers.
            abi::emit_store_to_sp(ctx.emitter, slot_arg, EVAL_TEMP_CELL_OFFSET);
            load_eval_scope_to_arg(ctx, 0);
            emit_eval_native_owner_name(ctx, &local.name);
            abi::emit_load_temporary_stack_slot(ctx.emitter, slot_arg, EVAL_TEMP_CELL_OFFSET);
        } else {
            load_eval_scope_to_arg(ctx, 0);
            emit_eval_native_owner_name(ctx, &local.name);
            abi::emit_frame_slot_address(ctx.emitter, slot_arg, offset);
        }
        // A cell nothing else reads retires its value like a plain slot.
        let shared = attached && !ctx.function.locals[local.slot.as_raw() as usize].is_eval_only_ref_cell;
        emit_eval_native_owner_call(ctx, shared);
        ctx.emitter.label(&skip);
    }
    for global in globals {
        if !matches!(global.ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
            || main_eval_local_supplies_global(ctx, &global.name)
        {
            continue;
        }
        let skip = ctx.next_label("eval_native_global_owner_unaccessed");
        emit_branch_if_eval_name_unaccessed(ctx.emitter, &global.name, EVAL_SCOPE_ACCESS_MASK_OFFSET, &skip);
        let symbol = ir_global_symbol(&global.name);
        ctx.data.add_comm(symbol.clone(), global.ty.codegen_repr().stack_size().max(8));
        load_eval_global_scope_to_arg(ctx, 0);
        emit_eval_native_owner_name(ctx, &global.name);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), &symbol);
        emit_eval_native_owner_call(ctx, false);
        ctx.emitter.label(&skip);
    }
    Ok(())
}

/// Loads the name and length arguments of a native owner registration.
fn emit_eval_native_owner_name(ctx: &mut FunctionContext<'_>, name: &str) {
    let (label, len) = ctx.data.add_string(name.as_bytes());
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), &label);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), len as i64);
}

/// Calls the registration once its arguments are loaded and checks its status. `shared` marks a
/// reference cell that other names read.
fn emit_eval_native_owner_call(ctx: &mut FunctionContext<'_>, shared: bool) {
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), i64::from(shared));
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_owner_v1");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
}

/// Turns references the fragment bound between variables into shared reference cells before the
/// reload, so that generated code adopts them.
pub(super) fn publish_eval_native_references(ctx: &mut FunctionContext<'_>) {
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_publish_v1");
    load_eval_context_to_arg(ctx, 0);
    load_eval_scope_to_arg(ctx, 1);
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
}

/// Makes both scopes forget the registered native slots before generated code reloads them.
pub(super) fn clear_eval_native_owners(ctx: &mut FunctionContext<'_>) {
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_owners_clear_v1");
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, &symbol);
    load_eval_global_scope_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, &symbol);
}

/// Flushes only dynamic-eval globals selected by the parsed fragment's access mask.
pub(super) fn flush_dynamic_eval_global_scope(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
) -> Result<()> {
    flush_eval_global_scope_with_mask(ctx, globals, Some(EVAL_SCOPE_ACCESS_MASK_OFFSET))
}

/// Flushes independently owned program-global cells, optionally guarded by a runtime mask.
fn flush_eval_global_scope_with_mask(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
    access_mask_offset: Option<usize>,
) -> Result<()> {
    for global in globals {
        if main_eval_local_supplies_global(ctx, &global.name) {
            continue;
        }
        let skip = access_mask_offset.map(|offset| {
            let skip = ctx.next_label("eval_global_flush_unaccessed");
            emit_branch_if_eval_name_unaccessed(ctx.emitter, &global.name, offset, &skip);
            skip
        });
        load_global_to_result(ctx, global);
        emit_owned_eval_scope_value(ctx.emitter, &global.ty);
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, result_reg, EVAL_TEMP_CELL_OFFSET);
        emit_eval_global_scope_set(ctx, global, EVAL_SCOPE_FLAG_OWNED);
        if let Some(skip) = skip {
            ctx.emitter.label(&skip);
        }
    }
    Ok(())
}

/// Branches when the saved conservative access mask does not select one PHP variable name.
pub(super) fn emit_branch_if_eval_name_unaccessed(
    emitter: &mut crate::codegen_support::emit::Emitter,
    name: &str,
    access_mask_offset: usize,
    label: &str,
) {
    let bit = eval_scope_name_mask(name).trailing_zeros();
    let scratch = abi::symbol_scratch_reg(emitter);
    // -- guard eval scope synchronization by the parsed name mask --
    emitter.comment("-- guard eval scope synchronization by the parsed name mask --");
    abi::emit_load_temporary_stack_slot(emitter, scratch, access_mask_offset);
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- skip an unaccessed AArch64 scope name --
            emitter.instruction(&format!("tbz {scratch}, #{bit}, {label}"));    // skip a native scope name the parsed dynamic fragment cannot access
        }
        Arch::X86_64 => {
            // -- skip an unaccessed x86_64 scope name --
            emitter.instruction(&format!("bt {scratch}, {bit}"));               // test the parsed dynamic fragment's conservative name bit
            emitter.instruction(&format!("jnc {label}"));                       // skip a native scope name the parsed dynamic fragment cannot access
        }
    }
}

/// Maps one case-sensitive PHP variable name onto the bridge's conservative mask bit.
fn eval_scope_name_mask(name: &str) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for byte in name.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    1_u64 << (hash & 63)
}

/// Gives scope-read EIR AOT an independent owner for every synchronized global cell.
pub(super) fn flush_eval_globals_to_local_scope(ctx: &mut FunctionContext<'_>, globals: &[EvalSyncGlobal]) {
    for global in globals {
        if main_eval_local_supplies_global(ctx, &global.name) {
            continue;
        }
        load_global_to_result(ctx, global);
        emit_owned_eval_scope_value(ctx.emitter, &global.ty);
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, result_reg, EVAL_TEMP_CELL_OFFSET);
        emit_eval_scope_set_name(ctx, &global.name, EVAL_SCOPE_FLAG_OWNED);
    }
}

/// Keeps top-level local process values authoritative when local and global eval scopes are shared.
fn main_eval_local_supplies_global(ctx: &FunctionContext<'_>, name: &str) -> bool {
    ctx.is_main
        && !main_name_uses_eval_global_scope(ctx, name)
        && ctx.function.locals.iter().any(|local| {
            local.kind == LocalKind::PhpLocal
                && local.name.as_deref() == Some(name)
                && eval_sync_type_supported(&local.php_type.codegen_repr())
        })
}

/// Loads a program-global symbol into result registers using its inferred type.
pub(super) fn load_global_to_result(ctx: &mut FunctionContext<'_>, global: &EvalSyncGlobal) {
    let symbol = ir_global_symbol(&global.name);
    let ty = global.ty.codegen_repr();
    ctx.data.add_comm(symbol.clone(), ty.stack_size().max(8));
    abi::emit_load_symbol_to_result(ctx.emitter, &symbol, &ty);
}

/// Retains existing Mixed cells or boxes raw values before transferring ownership to eval.
/// Native reentry can replace the source slot while eval still reads its original cell.
pub(super) fn emit_owned_eval_scope_value(
    emitter: &mut crate::codegen_support::emit::Emitter, ty: &PhpType,
) {
    if matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    } else {
        emit_box_current_value_as_mixed(emitter, ty);
    }
}

#[cfg(test)]
mod tests {
    use super::{emit_branch_if_eval_name_unaccessed, eval_sync_function_locals};
    use crate::codegen_support::{emit::Emitter, platform::Target};
    use crate::ir::{Function, IrType, LocalKind};
    use crate::types::PhpType;

    /// The eval inventory exposes each PHP name once and selects its active COW slot.
    #[test]
    fn eval_inventory_uses_parameter_shadows_under_php_names() {
        let mut function = Function::new("shadow_scope".to_string(), IrType::Void, PhpType::Void);
        let mut expected = Vec::new();
        for (name, ty) in [
            ("value", PhpType::Mixed),
            ("items", PhpType::Array(Box::new(PhpType::Mixed))),
        ] {
            let ir_type = IrType::from_php(&ty);
            function.add_local(Some(name.to_string()), ir_type, ty.clone(), LocalKind::PhpLocal);
            let shadow = function.add_local(Some(format!("{name}#cow")), ir_type, ty, LocalKind::PhpLocal);
            expected.push((name.to_string(), shadow));
        }
        let text = function.add_local(Some("text".to_string()), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        expected.push(("text".to_string(), text));
        let actual = eval_sync_function_locals(&function).into_iter()
            .map(|local| (local.name, local.slot)).collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }

    /// Compiler-generated frame locals never enter the inventory, privatized ones included.
    ///
    /// This is the single list both the pre-eval flush and the post-eval reload read, so a name
    /// appearing here would be publishable to `get_defined_vars()` inside the fragment AND
    /// writable back over the frame's hidden argument state. The user variable spelled like a
    /// hidden local's readable stem is in the same fixture to pin that the filter keys on the
    /// unforgeable marker rather than on the `__elephc_` prefix.
    #[test]
    fn eval_inventory_excludes_generated_frame_locals() {
        let mut function = Function::new("hidden_scope".to_string(), IrType::Void, PhpType::Void);
        let visible = function.add_local(
            Some("__elephc_func_arg_value".to_string()),
            IrType::Str,
            PhpType::Str,
            LocalKind::PhpLocal,
        );
        for hidden in [
            crate::func_args::HIDDEN_ARGS_PARAM.to_string(),
            crate::func_args::HIDDEN_ARGC_PARAM.to_string(),
            crate::names::generated_local_name("__elephc_foreach_3_9"),
            format!("{}#cow", crate::func_args::HIDDEN_ARGS_PARAM),
        ] {
            function.add_local(Some(hidden), IrType::Str, PhpType::Str, LocalKind::PhpLocal);
        }
        let actual = eval_sync_function_locals(&function).into_iter()
            .map(|local| (local.name, local.slot)).collect::<Vec<_>>();
        assert_eq!(actual, vec![("__elephc_func_arg_value".to_string(), visible)]);
    }

    /// Every supported target emits the same conservative stack-mask guard before scope I/O.
    #[test]
    fn eval_scope_access_guard_covers_all_supported_targets() {
        for target in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(target).unwrap());
            emit_branch_if_eval_name_unaccessed(
                &mut emitter,
                "sum",
                super::EVAL_SCOPE_ACCESS_MASK_OFFSET,
                "skip_sum",
            );
            let asm = emitter.output();
            if target == "linux-x86_64" {
                assert!(asm.contains("mov r11, QWORD PTR [rsp + 192]"), "{target}: {asm}");
                assert!(asm.contains("bt r11, 40"), "{target}: {asm}");
                assert!(asm.contains("jnc skip_sum"), "{target}: {asm}");
            } else {
                assert!(asm.contains("ldr x9, [sp, #192]"), "{target}: {asm}");
                assert!(asm.contains("tbz x9, #40, skip_sum"), "{target}: {asm}");
            }
        }
    }
}
