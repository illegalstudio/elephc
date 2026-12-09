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

/// Collects caller-scope globals that eval fragments inherit by name.
///
/// Request superglobals are implicit aliases in every PHP scope. The eval
/// bridge stores them in its dedicated global scope, so web-mode fragments
/// must mark the corresponding local-scope names as aliases even when the
/// source contains no explicit `global` statement.
pub(super) fn eval_global_aliases(ctx: &FunctionContext<'_>) -> Vec<EvalGlobalAlias> {
    let mut aliases = ctx
        .function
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
        .collect::<Vec<_>>();
    if ctx.module.web {
        for &name in crate::superglobals::SUPERGLOBALS {
            if aliases.iter().any(|alias| alias.name == name) {
                continue;
            }
            aliases.push(EvalGlobalAlias {
                name: name.to_string(),
                global_name: name.to_string(),
            });
        }
    }
    aliases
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
    ctx.shared.eval_sync_global_type_memoized(name, || {
        eval_sync_global_types(ctx.module).get(name).cloned().flatten()
    })
}

/// How far one global's type inference got while the bodies were walked.
enum GlobalTypeState {
    /// Every instruction seen so far agreed on this type.
    Inferred(PhpType),
    /// The answer is settled (`None`: unsupported or ambiguous).
    Settled(Option<PhpType>),
}

/// Answers `eval_sync_global_type` for every global at once by walking every function and
/// closure body once; a global no instruction names is absent (no type).
///
/// Memoized on the module: the first answer is computed before code generation releases the
/// bodies (`block_emit::precompute_body_facts`).
pub(in crate::codegen) fn eval_sync_global_types(
    module: &crate::ir::Module,
) -> std::sync::Arc<crate::fast_hash::FastMap<String, Option<PhpType>>> {
    module.scan_memo("sync_inventory::eval_sync_global_types", || {
        let mut states: crate::fast_hash::FastMap<String, GlobalTypeState> =
            crate::fast_hash::FastMap::default();
        for function in module.functions.iter().chain(module.closures.iter()) {
            for inst in &function.instructions {
                let Some(Immediate::GlobalName(data)) = inst.immediate else {
                    continue;
                };
                let Some(name) = module.data.global_names.get(data.as_raw() as usize) else {
                    continue;
                };
                // Only real global storage instructions make a name a program
                // global; eval scope ops reference names through the same data
                // pool without any global storage behind them.
                if !matches!(inst.op, Op::LoadGlobal | Op::LoadGlobalRefCell | Op::StoreGlobal | Op::GlobalRefCell | Op::RebindGlobalRefCell | Op::UnsetGlobal) {
                    continue;
                }
                if matches!(states.get(name), Some(GlobalTypeState::Settled(_))) {
                    continue;
                }
                let is_typed_superglobal = module.web && crate::superglobals::is_superglobal(name);
                let cli_superglobal_unspelled = !module.web
                    && crate::superglobals::CLI_POPULATED_SUPERGLOBALS.contains(&name.as_str());
                // Off-web a CLI superglobal is created by whoever first names it: the compiled seed
                // for a program that spells it, the interpreter for a fragment that names it (php's
                // auto_globals_jit). The compiler's own prelude functions (the session API reads and
                // writes `$_SERVER`/`$_ENV`) carry position-less spans and are not a spelling:
                // flushing their never-initialized storage would publish an empty entry that stops
                // the interpreter from creating the real one.
                if cli_superglobal_unspelled && inst.span.is_none_or(|span| span.line == 0) {
                    continue;
                }
                if !is_typed_superglobal {
                    // Regular globals always hold one boxed Mixed word (see
                    // `lower_store_global`); store operands carry narrower source
                    // types, so per-instruction inference would reject globals
                    // written as scalars and read back as Mixed after a barrier.
                    states.insert(name.clone(), GlobalTypeState::Settled(Some(PhpType::Mixed)));
                    continue;
                }
                let candidate = global_instruction_value_type(function, inst)
                    .map(|candidate| candidate.codegen_repr())
                    .filter(eval_sync_global_type_supported);
                let Some(candidate) = candidate else {
                    states.insert(name.clone(), GlobalTypeState::Settled(None));
                    continue;
                };
                match states.get(name) {
                    Some(GlobalTypeState::Inferred(existing)) if existing != &candidate => {
                        states.insert(name.clone(), GlobalTypeState::Settled(None));
                    }
                    Some(GlobalTypeState::Inferred(_)) => {}
                    _ => {
                        states.insert(name.clone(), GlobalTypeState::Inferred(candidate));
                    }
                }
            }
        }
        states
            .into_iter()
            .map(|(name, state)| {
                let answer = match state {
                    GlobalTypeState::Inferred(ty) => Some(ty),
                    GlobalTypeState::Settled(answer) => answer,
                };
                (name, answer)
            })
            .collect()
    })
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
    emit_eval_unrepresentable_locals(ctx);
    for local in locals {
        let skip = access_mask_offset.map(|offset| {
            let skip = ctx.next_label("eval_scope_flush_unaccessed");
            (offset, skip)
        });
        let may_be_unset = matches!(local.ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
        let absent = ctx.next_label("eval_scope_flush_absent");
        let done = ctx.next_label("eval_scope_flush_done");
        if let Some((offset, skip)) = &skip {
            emit_branch_if_eval_name_unaccessed(ctx.emitter, &local.name, *offset, skip);
        }
        // A heap-pointer local (array, hash, object) nothing has assigned yet holds a zero
        // pointer, and boxing that would publish an `array` entry of nothing: the fragment's
        // reload then rejects it as a non-array "native reference" write. Such a slot is the
        // frame's uninitialized marker too, as for a Mixed one. `$trace = debug_backtrace();`
        // after an `include` is the common spelling; the slot only exists as a pointer when no
        // reference cell stands in for it.
        let heap_may_be_uninitialized = matches!(
            local.ty.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Object(_)
        ) && !ctx.local_slot_ever_stores_ref_cell_pointer(local.slot);
        let may_be_unset = may_be_unset || heap_may_be_uninitialized;
        if heap_may_be_uninitialized {
            ctx.load_raw_local_to_result(local.slot)?;
            abi::emit_branch_if_int_result_zero(ctx.emitter, &absent);
        }
        ctx.load_eval_local_snapshot_to_mixed(local.slot)?;
        if may_be_unset && !heap_may_be_uninitialized {
            // Eval barriers widen PHP-visible locals to boxed Mixed storage. A zero slot is
            // therefore the frame's uninitialized marker, not PHP null (which has its own
            // non-null Mixed cell). Keep the materialized scope's visibility in sync so
            // `extract(..., EXTR_SKIP)` does not mistake a future local slot for an existing
            // caller variable.
            abi::emit_branch_if_int_result_zero(ctx.emitter, &absent);
        }
        let result_reg = abi::int_result_reg(ctx.emitter);
        abi::emit_store_to_sp(ctx.emitter, result_reg, EVAL_TEMP_CELL_OFFSET);
        // The snapshot is the scope's own reference (a fresh box or a retained Mixed), so the
        // scope owns it; a borrowed entry would strand one reference per eval.
        emit_eval_scope_set(ctx, local, EVAL_SCOPE_FLAG_OWNED | EVAL_SCOPE_FLAG_NATIVE_SNAPSHOT);
        emit_eval_native_local_type(ctx, local);
        if may_be_unset {
            abi::emit_jump(ctx.emitter, &done);
            ctx.emitter.label(&absent);
            emit_eval_scope_unset_name(ctx, &local.name);
            ctx.emitter.label(&done);
        }
        if let Some((_, skip)) = skip {
            ctx.emitter.label(&skip);
        }
    }
    Ok(())
}

/// Marks one statically named local as absent from the materialized eval scope.
pub(super) fn emit_eval_scope_unset_name(ctx: &mut FunctionContext<'_>, name: &str) {
    // `__elephc_eval_scope_unset` is the bridge's adapter. A scope-only program (every fragment
    // compiled ahead of time) links the runtime's own scope helpers instead, which keep no
    // unset entry: the name was never written to a scope that is built fresh for the barrier.
    if !ctx.module.required_runtime_features.eval_bridge {
        return;
    }
    let (name_label, name_len) = ctx.data.add_string(name.as_bytes());
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_symbol_address(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 1),
        &name_label,
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 2),
        name_len as i64,
    );
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_scope_unset");
    abi::emit_call_label(ctx.emitter, &symbol);
    emit_eval_status_check(ctx);
}

/// The Error text a fragment gets for a local whose type has no PHP value, if its type is one.
fn eval_unrepresentable_message(php_type: &PhpType) -> Option<String> {
    use crate::codegen_support::runtime::data::{
        BUFFER_VALUE_NAME, BUFFER_VALUE_PREFIX, BUFFER_VALUE_SUFFIX, PACKED_VALUE_NAME,
    };
    match php_type.codegen_repr() {
        PhpType::Buffer(_) => Some(format!("{BUFFER_VALUE_PREFIX}{BUFFER_VALUE_NAME}{BUFFER_VALUE_SUFFIX}")),
        PhpType::Packed(_) => Some(format!("{BUFFER_VALUE_PREFIX}{PACKED_VALUE_NAME}{BUFFER_VALUE_SUFFIX}")),
        PhpType::Pointer(_) => Some(format!("{BUFFER_VALUE_PREFIX}ptr as a PHP value")),
        _ => None,
    }
}

/// Whether any of `names` is a local of the running function that has no PHP value. A literal
/// fragment naming one must run through the bridge, whose scope raises the loud Error for every
/// use of the name; the compiled fragment reads and writes the scope entries directly and would
/// see an undefined variable instead.
pub(super) fn eval_fragment_names_unrepresentable_local<'a>(
    ctx: &FunctionContext<'_>,
    names: impl IntoIterator<Item = &'a String>,
) -> bool {
    let names: Vec<&String> = names.into_iter().collect();
    ctx.function.locals.iter().any(|local| {
        local.kind == LocalKind::PhpLocal
            && local.name.as_deref().is_some_and(|stored| {
                let name = stored.strip_suffix("#cow").unwrap_or(stored);
                names.iter().any(|candidate| candidate.as_str() == name)
            })
            && eval_unrepresentable_message(&local.php_type).is_some()
    })
}

/// Marks the PHP-visible locals that have NO PHP value (a `buffer<T>`, a packed record, a raw
/// pointer) in the eval scope, so a fragment that reads, tests or writes the name raises the loud
/// `Cannot use a value of type buffer as a PHP value` Error instead of seeing an undefined
/// variable (and, for a write, silently creating an unrelated one).
///
/// The mark rides the existing native-type entry (`__elephc_eval_scope_native_type_v1`): its type
/// text starts with `\u{1}` and carries the Error message.
fn emit_eval_unrepresentable_locals(ctx: &mut FunctionContext<'_>) {
    if !ctx.module.required_runtime_features.eval_bridge {
        return;
    }
    let function = ctx.function;
    for local in &function.locals {
        if local.kind != LocalKind::PhpLocal {
            continue;
        }
        let Some(stored) = local.name.as_deref() else { continue };
        let name = stored.strip_suffix("#cow").unwrap_or(stored);
        if crate::names::is_generated_local_name(name) {
            continue;
        }
        let Some(message) = eval_unrepresentable_message(&local.php_type) else { continue };
        let (name_label, name_len) = ctx.data.add_string(name.as_bytes());
        let (ty, ty_len) = ctx.data.add_string(format!("\u{1}{message}").as_bytes());
        load_eval_scope_to_arg(ctx, 0);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 1), &name_label);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 2), name_len as i64);
        abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 3), &ty);
        abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 4), ty_len as i64);
        let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_native_type_v1");
        abi::emit_call_label(ctx.emitter, &symbol);
        emit_eval_status_check(ctx);
    }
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

/// Flushes supported program globals into the eval global scope before eval.
pub(super) fn flush_eval_global_scope(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
) -> Result<()> {
    flush_eval_global_scope_with_mask(ctx, globals, None, EVAL_SCOPE_FLAG_OWNED)
}

/// Flushes the program globals as a CLEAN borrowed snapshot: each entry is published and marked
/// clean by name, so the entries the fragment wrote to names outside `globals` (a main-level
/// variable the program reads through its own slot) keep their dirty flag for the post-eval
/// reload. A scope-wide clear after this flush erased them.
pub(super) fn flush_eval_global_scope_as_clean_snapshot(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
) -> Result<()> {
    flush_eval_global_scope_with_mask(
        ctx,
        globals,
        None,
        EVAL_SCOPE_FLAG_OWNED | EVAL_SCOPE_FLAG_NATIVE_SNAPSHOT,
    )
}

/// Flushes only dynamic-eval globals selected by the parsed fragment's access mask.
pub(super) fn flush_dynamic_eval_global_scope(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
) -> Result<()> {
    flush_eval_global_scope_with_mask(ctx, globals, Some(EVAL_SCOPE_ACCESS_MASK_OFFSET), EVAL_SCOPE_FLAG_OWNED)
}

/// Flushes independently owned program-global cells, optionally guarded by a runtime mask.
fn flush_eval_global_scope_with_mask(
    ctx: &mut FunctionContext<'_>,
    globals: &[EvalSyncGlobal],
    access_mask_offset: Option<usize>,
    flags: i64,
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
        emit_eval_global_scope_set(ctx, global, flags);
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
    if ctx.shared.uses_shared_ref_cell(ctx.module, &global.name) {
        super::super::super::globals_constants::load_shared_global_to_result(ctx, &symbol, &ty);
        return;
    }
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
