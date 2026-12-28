//! Purpose:
//! Computes and emits stack-frame setup/teardown for the EIR backend.
//! Reuses the target-aware ABI frame helpers shared by the assembly emitter.
//!
//! Called from:
//! - `crate::codegen::block_emit`.
//!
//! Key details:
//! - Frame size is value-placement bytes plus the target frame footer, rounded to 16 bytes.
//! - Main currently exits through the process syscall used by normal executable output.
//! - Each frame stores the inherited concat-buffer offset so statement resets do not clobber
//!   `_concat_buf` slices that were passed in by the caller.
//! - Executable and library PHP frames publish cleanup activations so escaping exceptions
//!   release owned locals before control reaches the surviving catch or native host.
//! - Every frame saves the reserved nested-call register (x19/r12) unless it is a scalar leaf
//!   of register-neutral instructions, so the unwinder, frame cleanup callbacks, generator
//!   wrappers and native hosts that keep state in it across PHP calls get it back intact.
//! - Web handlers preserve every host callee-saved register before request reset can run.
//! - The CLI and `--web` process entries select PHP's startup `LC_CTYPE` (`C.UTF-8`, else
//!   `C`) before any PHP code runs; library entries leave the host's locale alone.

use std::collections::{HashMap, HashSet};

use crate::codegen::abi;
use crate::codegen::data_section::DataSection;
use crate::codegen::emit::Emitter;
use crate::codegen::platform::{Arch, Target};
use crate::codegen::{
    emit_box_current_value_as_mixed,
    emit_write_current_string_stderr, emit_write_literal_stderr,
};
use crate::codegen_support::data_section::DataWord;
use crate::codegen_support::try_handlers::{EXCEPTION_GUARD_SLOT_SIZE, TRY_HANDLER_SLOT_SIZE};
use crate::ir::{
    Function, GcControlOp, Immediate, LocalKind, LocalSlotId, Module, Op, RuntimeCallTarget,
    Terminator, ValueDef, ValueId,
};
use crate::ir_passes::{allocate_registers, Allocation};
use crate::names::{constant_storage_name, define_seen_symbol, ir_global_symbol, ir_global_written_symbol};
use crate::types::PhpType;

use super::context::FunctionContext;
use super::local_analysis::LocalSlotAnalysis;
use super::stack_guard;
use super::value_placement::{self, ValuePlacement};

mod destructor_cleanup;
mod return_epilogues;
mod gc_owners;
pub(super) mod reference_returns;
mod web_host_abi;
pub(super) use destructor_cleanup::is_destructor;
pub(super) use web_host_abi::preserve_host_callee_saved;

const FRAME_FOOTER_BYTES: usize = 16;
// Every activation has readable reader/line words, including synthetic frames hidden from backtraces.
const EXCEPTION_ACTIVATION_BYTES: usize = crate::codegen_support::try_handlers::ACTIVATION_OWNER_VISITOR_OFFSET + 8;

/// Bytes reserved for one addressable iterator state record.
///
/// Fourteen 8-byte words hold the source, cursor, current key/value, source snapshot, and two
/// owned successor-key anchors used to recover from associative-table relocation.
const ITERATOR_STATE_BYTES: usize = 112;

/// Symbol name for the C-callable `--web` top-level handler.
///
/// Emitted as a global label on the handler body and referenced by the
/// process-entry stub when it materializes the handler address for
/// `elephc_web_run`. Keeping it as one constant guarantees the label and the
/// reference never drift.
pub(super) const WEB_HANDLER_SYMBOL: &str = "_elephc_web_handler";

pub(crate) use crate::codegen_support::apm_init::APM_COLLECTOR_SYMBOL;
use crate::codegen_support::apm_init::{emit_apm_init_call, emit_event_active_slot, emit_probe_io_slots};

/// Complete fixed frame layout for spill slots, addressable locals, and the
/// callee-saved registers the register allocator decided to use.
pub(super) struct FrameLayout {
    pub(super) value_placement: ValuePlacement,
    pub(super) local_offsets: HashMap<LocalSlotId, usize>,
    pub(super) numeric_cell_offsets: HashMap<ValueId, usize>,
    /// Frame cells a runtime-typed `min()`/`max()` selection fills when a number wins.
    pub(super) guarded_cell_offsets: HashMap<ValueId, usize>,
    pub(super) numeric_seed_offsets: HashMap<LocalSlotId, usize>,
    pub(super) numeric_local_slots: HashSet<LocalSlotId>,
    /// Numeric locals whose every writer uses physically selected frame storage.
    pub(super) numeric_frame_only_slots: HashSet<LocalSlotId>,
    pub(super) numeric_values: HashSet<ValueId>,
    pub(super) ref_cell_state_offsets: HashMap<LocalSlotId, usize>,
    pub(super) try_handler_offsets: HashMap<i64, usize>,
    pub(super) exception_guard_offsets: HashMap<ValueId, usize>,
    pub(super) return_owner_guard_offsets: HashMap<LocalSlotId, usize>,
    pub(super) return_cleanup_skip_offset: Option<usize>,
    pub(super) concat_base_offset: usize,
    pub(super) exception_activation_offset: Option<usize>,
    pub(super) exception_cleanup_activation: bool,
    pub(super) backtrace_activation: bool,
    pub(super) frame_size: usize,
    pub(super) allocation: Allocation,
    pub(super) callee_saved_offsets: Vec<(&'static str, usize)>,
    pub(super) local_analysis: LocalSlotAnalysis,
}

/// Computes the register allocation and fixed stack slots for a function.
///
/// Scalar constants use recipes or registers without spill slots. Other SSA
/// values keep backing slots, and each callee-saved register gets a
/// dedicated save slot so the prologue/epilogue can preserve it. When
/// `regalloc_linear` is false the allocation is all-spilled, reproducing the
/// original stack-only behavior.
pub(super) fn layout_for_function(
    function: &Function,
    target: Target,
    regalloc_linear: bool,
    exception_activations: bool,
    backtrace_activations: bool,
) -> FrameLayout {
    let allocation = if regalloc_linear {
        allocate_registers(function, target)
    } else {
        Allocation::all_spilled()
    };

    let value_placement = value_placement::allocate(function, &allocation);
    let local_analysis = LocalSlotAnalysis::new(function);
    let mut local_offsets = HashMap::new();
    let mut offset = value_placement.total_slot_bytes;
    for local in &function.locals {
        // A parameter may be widened to Mixed storage after its signature has been fixed (for
        // example, bindColumn() promotes a string parameter to a durable ref-cell). Reserve the
        // larger of the local representation and the incoming ABI representation so saving a
        // two-word string cannot overlap the preceding widened one-word local.
        let incoming_param_bytes = function
            .params
            .get(local.id.as_raw() as usize)
            .map(|param| param.php_type.codegen_repr().stack_size())
            .unwrap_or(0);
        let local_bytes = if local.kind == LocalKind::IteratorState {
            ITERATOR_STATE_BYTES
        } else {
            value_placement::bytes_for(local.ir_type)
        };
        let bytes = local_bytes
            .max(local.php_type.codegen_repr().stack_size())
            .max(incoming_param_bytes);
        if bytes == 0 {
            continue;
        }
        offset += bytes;
        local_offsets.insert(local.id, offset);
    }
    let mut numeric_cell_offsets = HashMap::new();
    let numeric = super::stack_numeric::plan(function);
    for group in numeric.cell_groups {
        offset += 24;
        for value in group {
            numeric_cell_offsets.insert(value, offset);
        }
    }
    let mut numeric_seed_offsets = HashMap::new();
    for slot in numeric.seed_slots {
        offset += 24;
        numeric_seed_offsets.insert(slot, offset);
    }
    let mut guarded_cell_offsets = HashMap::new();
    for value in numeric.guarded {
        offset += 24;
        guarded_cell_offsets.insert(value, offset);
    }
    let numeric_frame_only_slots = super::stack_numeric::frame_only_locals(
        function, &numeric.locals, &numeric_cell_offsets, &numeric_seed_offsets,
    );
    let mut ref_cell_state_offsets = HashMap::new();
    let mut ref_cell_slots = local_analysis.ref_cell_slots().collect::<Vec<_>>();
    ref_cell_slots.sort_by_key(|slot| slot.as_raw());
    for slot in ref_cell_slots {
        offset += 8;
        ref_cell_state_offsets.insert(slot, offset);
    }
    let mut try_handler_offsets = HashMap::new();
    for token in try_handler_tokens(function) {
        offset += TRY_HANDLER_SLOT_SIZE;
        try_handler_offsets.insert(token, offset);
    }
    let mut exception_guard_offsets = HashMap::new();
    for inst in &function.instructions {
        if matches!(inst.immediate, Some(Immediate::RuntimeCall(crate::ir::RuntimeCallTarget::ExceptionGuardOwned))) {
            let token = inst.result.expect("owned-value guard produces its stack token");
            offset += EXCEPTION_GUARD_SLOT_SIZE;
            exception_guard_offsets.insert(token, offset);
        }
    }
    let guarded_slots = function.instructions.iter().filter_map(|inst| {
        if inst.op != Op::PushCallOperandOwner { return None; }
        match inst.immediate { Some(Immediate::LocalSlot(slot)) => Some(slot), _ => None }
    }).collect::<HashSet<_>>();
    let mut return_owner_guard_offsets = HashMap::new();
    for local in &function.locals {
        if local.kind == LocalKind::ReturnRefCell && guarded_slots.contains(&local.id) {
            offset += abi::CALL_OPERAND_OWNER_RECORD_BYTES;
            return_owner_guard_offsets.insert(local.id, offset);
        }
    }
    let mut callee_saved_offsets = Vec::new();
    for reg in allocation.used_callee_saved() {
        offset += 8;
        callee_saved_offsets.push((*reg, offset));
    }
    // Method/callable dispatch hand-uses the reserved nested-call register
    // (x19/r12) to hold a receiver across argument-lowering calls; it is
    // callee-saved but outside the allocator's tracking, so reserve a save slot
    // unless the function provably never touches it (issue #511).
    if function_may_use_nested_call_reg(function) {
        let reg = nested_call_reg_name(target.arch);
        if !callee_saved_offsets.iter().any(|(saved, _)| *saved == reg) {
            offset += 8;
            callee_saved_offsets.push((reg, offset));
        }
    }
    offset += 8;
    let concat_base_offset = offset;
    let return_cleanup_skip_offset = if function.blocks.iter().filter(|block|
        matches!(block.terminator, Some(Terminator::Return { .. }))).take(2).count() > 1
    {
        offset += 8;
        Some(offset)
    } else { None };
    let exception_activation_offset = if exception_activations || backtrace_activations {
        offset += EXCEPTION_ACTIVATION_BYTES;
        Some(offset)
    } else {
        None
    };
    let frame_size = align_to_16(offset + FRAME_FOOTER_BYTES);
    FrameLayout {
        value_placement,
        local_offsets,
        numeric_cell_offsets,
        guarded_cell_offsets,
        numeric_seed_offsets,
        numeric_local_slots: numeric.locals,
        numeric_frame_only_slots,
        numeric_values: numeric.proven_values,
        ref_cell_state_offsets,
        try_handler_offsets,
        exception_guard_offsets,
        return_owner_guard_offsets,
        return_cleanup_skip_offset,
        concat_base_offset,
        exception_activation_offset,
        exception_cleanup_activation: exception_activations,
        backtrace_activation: backtrace_activations,
        frame_size,
        allocation,
        callee_saved_offsets,
        local_analysis,
    }
}

/// Returns whether a body is a compiler-owned helper of a builtin class or prelude.
///
/// PHP has no such function, so its frame publishes no reader and no trace lists it: a prelude
/// that builds an exception in a factory still reports the public method that failed. The prefix
/// alone proves nothing for a method, whose name PHP code may choose freely, so the class must be
/// one elephc declares; for free functions `__elephc_` is reserved, and an outlined operator
/// (`__eir_boxed_operator@div`) has a character PHP names cannot contain. Such an operator also
/// borrows its operands, so a reader could print one its body has already released.
pub(super) fn is_compiler_helper(module: &Module, function: &Function) -> bool {
    let has_prefix = |name: &str, prefix: &str| crate::names::php_symbol_key(name).starts_with(prefix);
    match function.name.rsplit_once("::") {
        Some((class, method)) => {
            has_prefix(method, "__elephc")
                && module.class_infos.get(class).is_some_and(|info| info.is_internal)
        }
        // A helper that implements a builtin publishes the public name PHP lists in the trace.
        None => {
            function.source_name.is_none()
                && (has_prefix(&function.name, "__elephc_")
                    || (has_prefix(&function.name, "__eir_") && function.name.contains('@')))
        }
    }
}

/// Returns whether any emitted EIR body can request a PHP Core backtrace.
///
/// The predicate lives on `Module` beside `Module::calls_php_backtrace`, the narrower question
/// the inliner asks before splicing a method frame away. A module that can `throw` also keeps the
/// frame readers: every Throwable records PHP's stack trace by walking the activation chain with
/// them. So does a module that can print such a trace without a `throw` of its own (a Throwable it
/// only creates, or an error the runtime raises and the program catches).
pub(super) fn module_uses_backtrace(module: &Module) -> bool {
    module.uses_php_backtrace() || module_throws(module) || module.reads_throwable_traces()
}

/// Returns whether the module can raise an exception itself through a `throw` statement.
fn module_throws(module: &Module) -> bool {
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .any(|function| {
            function
                .blocks
                .iter()
                .any(|block| matches!(block.terminator, Some(Terminator::Throw { .. })))
                || function.instructions.iter().any(|inst| {
                    matches!(
                        inst.op,
                        Op::ThrowException | Op::ThrowError | Op::ThrowErrorValue
                    )
                })
        })
}

/// Returns whether any emitted EIR body can request a materialized `debug_backtrace()` array.
///
/// Only these modules need the heavy frame reader that builds a PHP frame hash.
pub(super) fn module_materializes_backtrace(module: &Module) -> bool {
    module.uses_php_backtrace()
}

/// Returns whether an emitted body can observe per-request GC timing metrics.
fn module_uses_gc_timing(module: &Module) -> bool {
    if module.required_runtime_features.eval_bridge {
        return true;
    }
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
        .flat_map(|function| function.instructions.iter())
        .any(|inst| {
            inst.op == Op::GcControl
                && matches!(
                    inst.immediate,
                    Some(Immediate::I64(selector))
                        if matches!(
                            GcControlOp::from_i64(selector),
                            Some(
                                GcControlOp::ApplicationTime
                                    | GcControlOp::CollectorTime
                                    | GcControlOp::DestructorTime
                                    | GcControlOp::FreeTime
                            )
                        )
                )
        })
}

/// Returns whether process shutdown can own an OS resource that needs explicit release.
fn module_uses_resource_inventory_cleanup(module: &Module) -> bool {
    if module.required_runtime_features.eval_bridge {
        return true;
    }
    module
        .functions
        .iter()
        .chain(module.class_methods.iter())
        .chain(module.closures.iter())
        .chain(module.fiber_wrappers.iter())
        .chain(module.callback_wrappers.iter())
        .chain(module.extern_callback_trampolines.iter())
        .chain(module.runtime_callable_invokers.iter())
        .flat_map(|function| function.instructions.iter())
        .any(|inst| {
            let id = match inst.immediate {
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(id)))
                | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                    target: id,
                    ..
                })) => id,
                _ => return false,
            };
            id.produces_resource_inventory_entry()
                || matches!(id, crate::ir::RuntimeFnId::StreamFilterRegister | crate::ir::RuntimeFnId::StreamWrapperRegister)
        })
}

/// Saves the callee-saved registers required by this frame into their reserved
/// frame slots, preserving the caller's values for the function's lifetime.
fn emit_callee_saved_saves(ctx: &mut FunctionContext<'_>) {
    if ctx.callee_saved_offsets.is_empty() {
        return;
    }
    ctx.emitter
        .comment("save callee-saved registers required by this frame");
    for (reg, offset) in ctx.callee_saved_offsets.clone() {
        abi::store_at_offset(ctx.emitter, reg, offset);
    }
}

/// Restores the callee-saved registers saved by `emit_callee_saved_saves`,
/// returning the caller's values before frame teardown.
fn emit_callee_saved_restores(ctx: &mut FunctionContext<'_>) {
    if ctx.callee_saved_offsets.is_empty() {
        return;
    }
    ctx.emitter
        .comment("restore callee-saved registers required by this frame");
    for (reg, offset) in ctx.callee_saved_offsets.clone() {
        abi::load_at_offset(ctx.emitter, reg, offset);
    }
}

/// Returns the unique try-handler tokens used by EIR `try_push_handler` opcodes.
fn try_handler_tokens(function: &Function) -> Vec<i64> {
    let mut tokens = Vec::new();
    for inst in &function.instructions {
        if inst.op != Op::TryPushHandler {
            continue;
        }
        let Some(Immediate::I64(token)) = inst.immediate else {
            continue;
        };
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    tokens
}

/// Returns the reserved "nested call" scratch register for `arch` — the
/// callee-saved register (`x19` / `r12`) that method- and callable-dispatch
/// lowering hand-uses to hold a receiver or descriptor across argument-lowering
/// calls. It lives outside the register allocator's pools, so a function that
/// uses it must reserve its own save slot (see `layout_for_function`). Mirrors
/// `abi::nested_call_reg`, which resolves the same register from an `Emitter`.
fn nested_call_reg_name(arch: Arch) -> &'static str {
    match arch {
        Arch::AArch64 => "x19",
        Arch::X86_64 => "r12",
    }
}

/// Decides whether a frame must save the reserved nested-call register.
///
/// The register is callee-saved but hand-used outside the allocator's tracking by many
/// lowerings: direct, virtual, interface and nullsafe method dispatch, closure and callable
/// descriptor invocation, dynamic construction, `__set` dispatch, the `__toString` ladder,
/// builtin callback dispatch, and x86_64 scratch sequences. A predicate that listed those users
/// missed a concrete-receiver method call, so a destructor calling `$this->close()` overwrote
/// the register the exception unwinder and its frame cleanup callbacks keep their state in,
/// and a generator body returned through a wrapper that had lost its Generator pointer.
///
/// The rule is therefore inverted: every frame saves the register unless all of its
/// instructions are register-neutral (see `op_is_nested_call_reg_neutral`) and every local is
/// a one-word scalar, so neither the body nor the prologue's parameter retains nor the
/// epilogue's local releases call anything that returns to this frame. Some x86_64 runtime
/// helpers treat r12 as scratch, so even a frame that only calls runtime code must save it.
/// Leaving an opcode out of the neutral set costs one store and one load per activation; only
/// adding one wrongly can lose the caller's register, which is why the set stays small.
fn function_may_use_nested_call_reg(function: &Function) -> bool {
    let scalar_locals = function
        .locals
        .iter()
        .all(|local| matches!(local.ir_type, crate::ir::IrType::I64 | crate::ir::IrType::F64));
    !(scalar_locals
        && function
            .instructions
            .iter()
            .all(|inst| op_is_nested_call_reg_neutral(inst.op)))
}

/// Returns true for opcodes whose lowering never writes the reserved nested-call register.
///
/// Each member lowers inline to the result and fixed scratch registers and makes no call that
/// returns to this frame: the only calls are on error paths (a zero divisor, a negative shift
/// count), which throw through the unwinder. The default is `false`,
/// so a new opcode saves the register until its lowering is audited.
fn op_is_nested_call_reg_neutral(op: Op) -> bool {
    matches!(
        op,
        // Scalar constants materialized into the result register.
        Op::ConstI64 | Op::ConstBool | Op::ConstNull | Op::ConstF64
        // Integer arithmetic, bitwise and shifts (`lower_inst::arithmetic`).
        | Op::IAdd | Op::ISub | Op::IMul | Op::INeg | Op::IDiv | Op::ISMod
        | Op::IBitAnd | Op::IBitOr | Op::IBitXor | Op::IBitNot | Op::IShl | Op::IShrA
        // Floating-point arithmetic (`lower_inst::floats` and `arithmetic::lower_float_div`).
        | Op::FAdd | Op::FSub | Op::FMul | Op::FDiv | Op::FNeg
        // Scalar comparisons and int-to-float promotion.
        | Op::ICmp | Op::FCmp | Op::IToF
        // Value forwarding and statement markers.
        | Op::Move | Op::Borrow | Op::Nop | Op::ConcatReset
    )
}

/// Emits the process-entry prologue for the EIR main function.
pub(super) fn emit_main_prologue(ctx: &mut FunctionContext<'_>) {
    if ctx.emitter.target.arch == Arch::AArch64 {
        ctx.emitter.raw(".align 2");
    }
    ctx.emitter.blank();
    ctx.emitter.entry_label();
    abi::emit_frame_prologue(ctx.emitter, ctx.frame_size);
    capture_concat_base(ctx);
    emit_callee_saved_saves(ctx);
    ctx.emitter.comment("save argc/argv to globals");
    abi::emit_store_process_args_to_globals(ctx.emitter);
    if let Some(hook) = ctx.emitter.exit_hook.clone() {
        ctx.emitter.comment("let the runtime's exit paths shut the hosted PHP extensions down");
        let scratch = abi::int_result_reg(ctx.emitter);
        abi::emit_symbol_address(ctx.emitter, scratch, &hook);
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_exit_hook", 0);
    }
    // Measure the stack only after argc/argv are safe in globals: the initializer is an
    // ordinary call and clobbers the C-ABI argument registers they arrive in. `main` itself
    // is never guarded — it is the root of every call chain and runs before the floor exists.
    stack_guard::emit_stack_limit_init_call(ctx.emitter);
    crate::codegen_support::fd_tables::emit_mark_standard_streams_once_call(ctx.emitter);
    // php_module_startup() selects C.UTF-8 for LC_CTYPE before any script runs.
    crate::codegen_support::runtime::emit_startup_locale_call(ctx.emitter);
    // The PHP CLI ignores SIGPIPE: a write to a closed pipe fails with EPIPE (echo then aborts
    // with status 255, fwrite() returns false) instead of killing the process. Only the
    // executable entry does this; library hosts keep their own disposition.
    ctx.emitter.comment("ignore SIGPIPE like the PHP CLI");
    abi::emit_call_label(ctx.emitter, "__rt_ignore_sigpipe");
    if module_uses_gc_timing(ctx.module) {
        abi::emit_call_label(ctx.emitter, "__rt_gc_request_start");
    }
    emit_probe_init(ctx);
    register_main_instr(ctx);
    emit_instr_init(ctx);
    emit_display_errors_configuration(ctx);
    emit_time_limit_configuration(ctx);
    // The assertion directives start at the program's startup values (`--ini`, `elephc.toml`).
    abi::emit_call_label(ctx.emitter, "__rt_assert_reset");
    emit_opcache_configuration(ctx);
    if ctx.heap_debug {
        ctx.emitter.comment("enable heap debug flag");
        abi::emit_enable_heap_debug_flag(ctx.emitter);
    }
    zero_initialize_main_cleanup_locals(ctx);
    initialize_nullable_scalar_locals(ctx);
    initialize_ref_cell_state_slots(ctx);
    zero_initialize_ref_cell_owner_locals(ctx);
    zero_initialize_eval_context_locals(ctx);
    zero_initialize_eval_scope_locals(ctx);
    store_argc_global_if_needed(ctx);
    store_argv_global_if_needed(ctx);
    store_argc_local_if_present(ctx);
    store_argv_local_if_present(ctx);
    emit_registered_instr_enter(ctx);
    let entry_label = ctx.emitter.entry_symbol();
    emit_exception_activation_push(ctx, entry_label);
}

/// Emits a callable function prologue using an already-resolved entry label.
pub(super) fn emit_function_prologue_with_label(
    ctx: &mut FunctionContext<'_>,
    entry_label: &str,
) -> crate::codegen::Result<()> {
    if ctx.emitter.target.arch == Arch::AArch64 {
        ctx.emitter.raw(".align 2");
    }
    ctx.emitter.blank();
    ctx.emitter.label_global(entry_label);
    abi::emit_frame_prologue(ctx.emitter, ctx.frame_size);
    // The depth check runs before anything is written to the new frame and before the
    // incoming arguments are spilled, so it only needs x9 (AArch64) / no register at all
    // (x86_64) and cannot disturb the ABI. Placing it after the frame has been reserved
    // means the compare already accounts for this function's own frame size.
    let stack_ok_label = ctx.next_label("stack_ok");
    stack_guard::emit_stack_limit_check(ctx.emitter, &stack_ok_label);
    emit_call_counter_increment(ctx, entry_label);
    capture_concat_base(ctx);
    emit_callee_saved_saves(ctx);

    // Save every incoming argument before any parameter post-processing can call
    // a runtime helper and clobber caller-saved argument registers.
    let mut incoming_args = abi::IncomingArgCursor::for_target(ctx.emitter.target, 0);
    for (index, param) in ctx.function.params.iter().enumerate() {
        let slot = LocalSlotId::from_raw(index as u32);
        let offset = ctx.local_offset(slot)?;
        abi::emit_store_incoming_param(
            ctx.emitter,
            &param.name,
            &param.php_type,
            offset,
            param.by_ref,
            &mut incoming_args,
        );
    }

    // Once all ABI inputs are safe in their frame slots, materialize any widened
    // Mixed boxes and retain the parameters whose slots become callee-owned.
    for (index, param) in ctx.function.params.iter().enumerate() {
        let slot = LocalSlotId::from_raw(index as u32);
        let offset = ctx.local_offset(slot)?;
        let local_ty = ctx.local_php_type(slot)?;
        let converted_to_owned_mixed = !param.by_ref
            && local_ty.codegen_repr() == PhpType::Mixed
            && param.php_type.codegen_repr() != PhpType::Mixed;
        // Before any widening box: a `?ptr<T>` slot later widened to `mixed` boxes the
        // normalized word, so a null bound by the caller becomes a PHP null cell.
        if !param.by_ref && crate::types::is_nullable_pointer_type(&param.php_type) {
            normalize_nullable_pointer_param(ctx, offset);
        }
        if param.by_ref && crate::types::is_nullable_pointer_type(&param.php_type) {
            normalize_nullable_pointer_ref_param(ctx, offset);
        }
        // A `null` parameter (such as a by-value capture of a `null` local) carries no ABI
        // value, so nothing above wrote its slot. When the body also stores pointers or packed
        // record addresses into it, the slot is a pointer word and must start as address 0.
        if !param.by_ref
            && matches!(param.php_type.codegen_repr(), PhpType::Void | PhpType::Never)
            && matches!(local_ty.codegen_repr(), PhpType::Pointer(_))
        {
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        }
        if converted_to_owned_mixed {
            abi::emit_load(ctx.emitter, &param.php_type.codegen_repr(), offset);
            // The declared type, so a `?ptr<T>` parameter boxes address 0 as PHP null.
            emit_box_current_value_as_mixed(ctx.emitter, &param.php_type);
            abi::emit_store(ctx.emitter, &PhpType::Mixed, offset);
        }
        if !param.by_ref && ctx.owns_parameter_slot(slot) && !converted_to_owned_mixed {
            retain_owned_parameter_local(ctx.emitter, offset, &local_ty);
        }
    }
    zero_initialize_function_cleanup_locals(ctx);
    initialize_nullable_scalar_locals(ctx);
    initialize_ref_cell_state_slots(ctx);
    zero_initialize_ref_cell_owner_locals(ctx);
    zero_initialize_eval_context_locals(ctx);
    zero_initialize_eval_scope_locals(ctx);
    emit_exception_activation_push(ctx, entry_label);
    // Instrument entry runs LAST in the prologue: the incoming arguments are
    // already spilled to their slots, so a call clobbering the argument/scratch
    // registers is safe. Callee-saved registers are already preserved above.
    emit_instr_enter(ctx);
    Ok(())
}

/// Rewrites a PHP null bound to a `?ptr<T>` parameter into the null pointer word.
///
/// Every call surface (methods, constructors, closures, callables, omitted `= null` defaults)
/// binds a literal `null` as the shared null sentinel, which would read as a live address. The
/// callee is the one place they all meet, so the slot is normalized here: the sentinel becomes
/// address 0, the null of a `?ptr<T>`, and every real address is left alone.
fn normalize_nullable_pointer_param(ctx: &mut FunctionContext<'_>, offset: usize) {
    // -- rewrite a null sentinel bound to a ?ptr<T> parameter into the null pointer word --
    abi::emit_load(ctx.emitter, &PhpType::Int, offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::sentinels::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // did the caller bind PHP null to this pointer parameter?
            ctx.emitter.instruction("csel x0, xzr, x0, eq");                    // turn the null sentinel into the null pointer word
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r11", crate::codegen::sentinels::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r11");                            // did the caller bind PHP null to this pointer parameter?
            abi::emit_load_int_immediate(ctx.emitter, "r11", 0);
            ctx.emitter.instruction("cmove rax, r11");                          // turn the null sentinel into the null pointer word
        }
    }
    abi::emit_store(ctx.emitter, &PhpType::Int, offset);
}

/// Rewrites a null sentinel in the caller's storage bound to a `?ptr<T>` by-reference parameter.
///
/// The slot holds the address of the caller's variable. A caller variable that holds PHP null
/// (`$x = null`, or a value only known to be null after a guard) carries the shared null
/// sentinel, which the callee would read as a live address; it becomes address 0 in place, so
/// both sides agree that the pointer is null. Mixed or hash-backed caller variables never reach
/// here: the checker refuses them for a typed by-reference parameter.
fn normalize_nullable_pointer_ref_param(ctx: &mut FunctionContext<'_>, offset: usize) {
    // -- rewrite a null sentinel in the caller's ?ptr<T> storage into the null pointer word --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset(ctx.emitter, "x10", offset);
            abi::emit_load_from_address(ctx.emitter, "x0", "x10", 0);
            abi::emit_load_int_immediate(ctx.emitter, "x9", crate::codegen::sentinels::NULL_SENTINEL);
            ctx.emitter.instruction("cmp x0, x9");                              // does the caller's variable hold PHP null?
            ctx.emitter.instruction("csel x0, xzr, x0, eq");                    // turn the null sentinel into the null pointer word
            abi::emit_store_to_address(ctx.emitter, "x0", "x10", 0);
        }
        Arch::X86_64 => {
            abi::load_at_offset(ctx.emitter, "r10", offset);
            abi::emit_load_from_address(ctx.emitter, "rax", "r10", 0);
            abi::emit_load_int_immediate(ctx.emitter, "r11", crate::codegen::sentinels::NULL_SENTINEL);
            ctx.emitter.instruction("cmp rax, r11");                            // does the caller's variable hold PHP null?
            abi::emit_load_int_immediate(ctx.emitter, "r11", 0);
            ctx.emitter.instruction("cmove rax, r11");                          // turn the null sentinel into the null pointer word
            abi::emit_store_to_address(ctx.emitter, "rax", "r10", 0);
        }
    }
}

/// Returns the label of the function-level frame reader published in the activation record.
fn frame_reader_label(entry_label: &str) -> String {
    format!("{entry_label}__bt_reader")
}

/// Publishes one cleanup and/or backtrace activation for a PHP frame.
fn emit_exception_activation_push(ctx: &mut FunctionContext<'_>, entry_label: &str) {
    let Some(offset) = ctx.exception_activation_offset else {
        return;
    };
    let callback = format!("{entry_label}__cdylib_exception_cleanup");
    ctx.emitter.comment("publish PHP frame activation");
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_exc_call_frame_top", 0);
    abi::store_at_offset(ctx.emitter, scratch, offset);
    if ctx.exception_cleanup_activation {
        abi::emit_symbol_address(ctx.emitter, scratch, &callback);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    }
    abi::store_at_offset(ctx.emitter, scratch, offset - 8);
    let frame_pointer = match ctx.emitter.target.arch {
        Arch::AArch64 => "x29",
        Arch::X86_64 => "rbp",
    };
    abi::store_at_offset(ctx.emitter, frame_pointer, offset - 16);
    // Main carries source coordinates for generated diagnostics but is not a PHP-visible
    // backtrace frame, so its reader stays null.
    if ctx.backtrace_activation && !ctx.is_main {
        // The reader is a local label inside the body: a GOT entry would resolve to its section's
        // start on AArch64, i.e. to the function itself.
        abi::emit_local_symbol_address(ctx.emitter, scratch, &frame_reader_label(entry_label));
    } else {
        abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    }
    abi::store_at_offset(ctx.emitter, scratch, offset - 24);
    // Synthetic cleanup frames still retain their incoming source coordinate. Their
    // reader stays absent, so PHP backtraces omit them while generated diagnostics can
    // recover source coordinates through helpers that do not appear in PHP backtraces.
    if ctx.backtrace_enabled {
        abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_php_backtrace_next_line", 0);
    }
    abi::store_at_offset(ctx.emitter, scratch, offset - 32);
    if ctx.exception_cleanup_activation
        && (ctx.module.required_runtime_features.fiber || ctx.module.required_runtime_features.generator)
    {
        abi::emit_symbol_address(ctx.emitter, scratch, &format!("{entry_label}__gc_frame_owners"));
    } else {
        abi::emit_load_int_immediate(ctx.emitter, scratch, 0);
    }
    abi::store_at_offset(ctx.emitter, scratch, offset - crate::codegen_support::try_handlers::ACTIVATION_OWNER_VISITOR_OFFSET);
    abi::emit_frame_slot_address(ctx.emitter, scratch, offset);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_exc_call_frame_top", 0);
}

/// Withdraws the frame reader before a returning frame releases its locals.
///
/// A destructor run by that cleanup can request a backtrace or create an exception. PHP no longer
/// lists the returning function there, and its parameter slots may already hold released values.
fn emit_backtrace_reader_retire(ctx: &mut FunctionContext<'_>) {
    let Some(offset) = ctx.exception_activation_offset else {
        return;
    };
    let runs_destructors = ctx.function.locals.iter().any(|local| {
        !matches!(
            local.php_type.codegen_repr(),
            PhpType::Int | PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Str | PhpType::Void
        )
    });
    if !ctx.backtrace_activation || ctx.is_main || !runs_destructors {
        return;
    }
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset - 24);
}

/// Removes the current PHP frame from the cleanup activation chain on return.
fn emit_exception_activation_pop(ctx: &mut FunctionContext<'_>) {
    let Some(offset) = ctx.exception_activation_offset else {
        return;
    };
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::load_at_offset(ctx.emitter, scratch, offset);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_exc_call_frame_top", 0);
}

/// Emits a non-escaping cleanup callback for one abandoned PHP activation.
pub(super) fn emit_exception_cleanup_callback(
    ctx: &mut FunctionContext<'_>,
    entry_label: &str,
) {
    if ctx.backtrace_activation && !ctx.is_main && ctx.exception_activation_offset.is_some() {
        let materialize = module_materializes_backtrace(ctx.module);
        super::lower_inst::emit_function_frame_reader(
            ctx,
            &frame_reader_label(entry_label),
            materialize,
        )
        .expect("frame reader emission");
    }
    if !ctx.exception_cleanup_activation {
        return;
    }
    if ctx.module.required_runtime_features.fiber || ctx.module.required_runtime_features.generator {
        gc_owners::emit(ctx, entry_label);
    }
    let callback = format!("{entry_label}__cdylib_exception_cleanup");
    ctx.emitter.blank();
    ctx.emitter.comment("exceptional PHP frame cleanup callback");
    if is_destructor(ctx.function) {
        destructor_cleanup::emit_callback(ctx, entry_label);
        return;
    }
    ctx.emitter.label_global(&callback);
    ctx.unwinding_cleanup = true;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #32");                         // reserve an aligned callback frame
            ctx.emitter.instruction("stp x29, x30, [sp, #16]");                 // preserve the callback frame chain and return address
            ctx.emitter.instruction("str x19, [sp, #8]");                       // preserve the scratch stack-base register
            ctx.emitter.instruction("mov x19, sp");                             // remember the callback stack before cleanup switches frames
            ctx.emitter.instruction("mov x29, x0");                             // select the abandoned PHP frame passed by the unwinder
            emit_function_local_epilogue_cleanup(ctx, None, None);
            ctx.emitter.instruction("mov sp, x19");                             // restore the callback stack after frame-relative cleanup
            ctx.emitter.instruction("ldr x19, [sp, #8]");                       // restore the caller's scratch stack-base register
            ctx.emitter.instruction("ldp x29, x30, [sp, #16]");                 // restore the callback frame chain and return address
            ctx.emitter.instruction("add sp, sp, #32");                         // release the aligned callback frame
            ctx.emitter.instruction("ret");                                     // return to the exception frame walker
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve the callback caller's frame pointer
            ctx.emitter.instruction("mov rbp, rsp");                            // establish the callback frame pointer
            ctx.emitter.instruction("push r12");                                // preserve the stack-base register used across cleanup calls
            ctx.emitter.instruction("sub rsp, 8");                              // keep the callback stack aligned for nested cleanup calls
            ctx.emitter.instruction("mov r12, rbp");                            // remember the callback frame before selecting the PHP frame
            ctx.emitter.instruction("mov rbp, rdi");                            // select the abandoned PHP frame passed by the unwinder
            emit_function_local_epilogue_cleanup(ctx, None, None);
            ctx.emitter.instruction("mov rbp, r12");                            // restore the callback frame after PHP-local cleanup
            ctx.emitter.instruction("lea rsp, [rbp - 8]");                      // discard cleanup-call stack temporaries and padding
            ctx.emitter.instruction("pop r12");                                 // restore the caller's preserved stack-base register
            ctx.emitter.instruction("pop rbp");                                 // restore the caller's frame pointer
            ctx.emitter.instruction("ret");                                     // return to the exception frame walker
        }
    }
    ctx.unwinding_cleanup = false;
}

/// Retains a mutable by-value parameter so its frame slot has one callee-owned reference.
fn retain_owned_parameter_local(emitter: &mut Emitter, offset: usize, ty: &PhpType) {
    abi::emit_load(emitter, ty, offset);
    if !matches!(ty, PhpType::Str) {
        abi::emit_incref_if_refcounted(emitter, ty);
    }
    // `emit_store` performs the string persist itself; other refcounted values
    // were retained explicitly above and are stored without another incref.
    abi::emit_store(emitter, ty, offset);
}

/// Captures the caller-visible concat-buffer offset as this frame's reset base.
fn capture_concat_base(ctx: &mut FunctionContext<'_>) {
    let scratch = abi::temp_int_reg(ctx.emitter.target);
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_concat_off", 0);
    abi::store_at_offset(ctx.emitter, scratch, ctx.concat_base_offset);
}

/// Emits frame teardown and exits the process with status 0.
///
/// The top-level body emits this epilogue INLINE at every `return` terminator
/// (it has no shared epilogue label to jump to, unlike user functions). It must
/// therefore emit a full self-contained epilogue on EVERY call — a one-shot guard
/// would leave all but the first `return` falling through into later blocks. The
/// trailing caller in `block_emit` is already gated on `!epilogue_emitted`, so the
/// final epilogue is still emitted at most once when the body has no `return`.
pub(super) fn emit_main_epilogue(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.blank();
    ctx.emitter.comment("epilogue + exit(0)");
    // Drain still-active output buffers before any teardown so user output
    // handlers (including eval-registered ones) run while locals, statics, and
    // the eval context are still alive. The exit-path flush in abi::emit_exit
    // stays as the guard for exit()/die() and fatal terminations. php-src calls the functions
    // register_shutdown_function() queued first, so their output still reaches open buffers.
    abi::emit_shutdown_functions_call(ctx.emitter, false);
    abi::emit_call_label(ctx.emitter, "__rt_ob_flush_all");
    if ctx.uses_pcntl_signal_handlers() {
        abi::emit_call_label(ctx.emitter, "__rt_pcntl_release_handlers");
    }
    emit_main_local_epilogue_cleanup(ctx);
    emit_main_static_local_cleanup(ctx);
    emit_main_global_epilogue_cleanup(ctx);
    let (static_properties, hosting_tables) =
        super::runtime_metadata::static_properties_hosting_last(ctx.module);
    emit_main_static_property_cleanup(ctx, static_properties);
    // The objects only a tick function's arguments or receiver keep alive are destructed after
    // the script's variables, as php-src's `zend_call_destructors()` reaches them last.
    abi::emit_call_label(ctx.emitter, "__rt_tick_release");
    // Collect PHP cycles while eval declarations and hosted extension state are alive.
    emit_shutdown_cycle_collection(ctx.emitter);
    emit_eval_context_epilogue_cleanup(ctx);
    // Hosted extensions end the request (RSHUTDOWN) after the program's destructors, then their
    // hosting tables release the engine objects (`free_obj` may still use module state), and the
    // exit sequence's hook runs MSHUTDOWN last: php-src's `php_request_shutdown` frees the object
    // store before `php_module_shutdown`. The hook's own RSHUTDOWN then finds no request left.
    if !hosting_tables.is_empty() && super::block_emit::module_hosts_php_ext(ctx.module) {
        let symbol = ctx.emitter.target.extern_symbol(super::block_emit::HOSTED_REQUEST_SHUTDOWN);
        abi::emit_call_label(ctx.emitter, &symbol);
    }
    emit_main_static_property_cleanup(ctx, hosting_tables);
    // Last owner teardown: a destructor above, or an engine object a hosting table released, may
    // still reach C code that calls a callback.
    if module_binds_extern_callbacks(ctx.module) {
        abi::emit_call_label(ctx.emitter, EXTERN_CALLBACK_RELEASE_LABEL);
    }
    if module_uses_resource_inventory_cleanup(ctx.module) {
        abi::emit_call_label(ctx.emitter, "__rt_resource_inventory_reset");
    }
    if ctx.module.required_runtime_features.mbstring || ctx.module.required_runtime_features.eval_bridge {
        abi::emit_call_label(ctx.emitter, "__rt_mbstring_release_catalog");
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_registry_cleanup");
    // php-src frees the string `strtok()` holds at request shutdown.
    abi::emit_call_label(ctx.emitter, "__rt_strtok_release");
    // php-src restores the ini directives a script changed at request shutdown, and its
    // `max_execution_time` handler disarms the timer there, after the shutdown functions.
    abi::emit_call_label(ctx.emitter, "__rt_include_path_release");
    abi::emit_call_label(ctx.emitter, "__rt_time_limit_release");
    abi::emit_call_label(ctx.emitter, "__rt_assert_reset");
    abi::emit_call_label(ctx.emitter, "__rt_highlight_release");
    // The startup `assert.callback` binding `{main}` made lives until the program ends; an
    // application lifecycle keeps it for its requests.
    if !ctx.module.web_application {
        abi::emit_call_label(ctx.emitter, "__rt_assert_callback_release_startup");
    }
    // Runtime-arbitrated constant slots run their destructors and release after every cleanup
    // and engine drain above (including the mbstring deferred-capture drain and the stream
    // registry), so all of those destructors still saw the constants defined and readable, as
    // php-src keeps the constant table registered until after the request's destructors. The
    // destructor pass runs first and keeps each object alive (the helper's called-mark makes
    // it run exactly once), so the release pass below frees without re-running anything; the
    // generic global cleanup skipped these slots, so the release routine is their only
    // releaser. The repeated global sweep then collects globals written by the destructors
    // both routines ran (php-src collects such writes in the symbol-table cleanup that
    // follows every destructor); already-zeroed slots make the repeated decref a safe no-op.
    // The block sits before the last-error clear so a duplicate-define warning a destructor
    // emits is retired by it, like every other shutdown diagnostic.
    if !ctx.module.conditional_constant_names.is_empty() {
        abi::emit_call_label(ctx.emitter, CONSTANT_SLOTS_DTOR_LABEL);
        abi::emit_call_label(ctx.emitter, CONSTANT_SLOTS_RELEASE_LABEL);
        emit_main_global_epilogue_cleanup(ctx);
        // A destructor either routine or the repeated sweep ran can throw; propagate it as
        // the shutdown cleanups do.
        abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), "_exc_value", 0);
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
    }
    // php-src frees the last error at request shutdown (`php_free_request_globals`).
    abi::emit_call_label(ctx.emitter, "__rt_error_clear_last");
    // The exact root brackets every PHP callback that shutdown can invoke:
    // output handlers above and object destructors from the cleanup paths. If
    // it exits earlier, those functions become disconnected graph roots and
    // their work no longer partitions `{main}`.
    emit_instr_exit(ctx);
    emit_exception_activation_pop(ctx);
    emit_callee_saved_restores(ctx);
    abi::emit_frame_restore(ctx.emitter, ctx.frame_size);
    // Everything below is a call on a torn-down frame, and on x86_64 that frame
    // is 8 bytes off what the ABI promises a callee.
    abi::emit_teardown_call_alignment(ctx.emitter);
    emit_probe_dump(ctx);
    if ctx.gc_stats {
        emit_gc_stats(ctx);
    }
    if ctx.shared.counters {
        emit_counters_dump(ctx);
    }
    if ctx.shared.instrument.is_on() {
        emit_instr_dump(ctx);
    }
    if ctx.heap_debug {
        ctx.emitter
            .comment("heap-debug: print allocator summary and leak report to stderr");
        abi::emit_call_label(ctx.emitter, "__rt_heap_debug_report");
    }
    abi::emit_exit(ctx.emitter, 0);
    ctx.epilogue_emitted = true;
}

/// Routine that releases every callable descriptor an extern callback slot retains.
pub(super) const EXTERN_CALLBACK_RELEASE_LABEL: &str = "__rt_release_extern_callbacks";

/// Returns whether any extern takes a callable, so a callback slot may hold a descriptor.
pub(super) fn module_binds_extern_callbacks(module: &Module) -> bool {
    module
        .extern_decls
        .iter()
        .any(|decl| decl.params.iter().any(|param| matches!(param.php_type, PhpType::Callable)))
}

/// Emits the routine releasing each extern callback slot's descriptor and clearing the slot.
///
/// A slot keeps the last callable handed to a C callback alive for the program's life, since C
/// may call it at any time. Program exit releases them before the heap report, and the `--web`
/// reset does too: the descriptor lives in the request arena, so a slot surviving the reset
/// would hand the next binding a retired descriptor to release.
pub(super) fn emit_extern_callback_release_routine(emitter: &mut Emitter, data: &DataSection) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment("--- extern callback descriptor slots release ---");
    emitter.label_global(EXTERN_CALLBACK_RELEASE_LABEL);
    abi::emit_frame_prologue(emitter, 16);
    for slot in data.extern_callback_slots() {
        abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), slot, 0);
        abi::emit_store_zero_to_symbol(emitter, slot, 0);
        crate::codegen::callable_descriptor::emit_release_current_descriptor(emitter);
    }
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Kind-word bit used by the payload destructor walk as its visited mark for containers.
///
/// PHP arrays share storage through copy-on-write, so one conditional constant can hold a
/// diamond graph whose two elements reference the same child array; repeating that shape
/// across levels makes an unmarked recursive walk visit each shared child once per reference
/// and the shutdown work grow exponentially in the depth while the graph grows linearly.
/// The walk therefore marks every container it enters (indexed arrays, hashes, Mixed cells)
/// with this bit and skips containers already carrying it, so each distinct container is
/// walked once and the work stays linear in the distinct graph. Objects are leaves and need
/// no mark: a repeated visit costs one helper call that no-ops on the destructor-called mark.
///
/// Bit 25 is unused by every other kind-word reader on both targets (kind byte 0-7,
/// value_type 8-14, destructor-called 14, COW 15, GC reachable/candidate 16/17, destructor
/// pin and snapshot ownership 18, GC root anchor 20; x86_64 keeps its heap magic in the high
/// 32 bits), and no allocator ever stamps it. The mark persists until the container is freed
/// or COW-cloned — shallow clones mask the kind word to the low 16 bits, so clones never
/// inherit it — and every container the walk can reach is freed by the release pass of the
/// same request (or the next reset), so a stale mark can only skip work whose destructors
/// already ran (kind bit 14) or that an intervening exit() abandoned, which php also skips.
pub(super) const CONSTANT_SLOTS_WALK_VISITED_BIT: u32 = 25;

/// Label of the shared walk that runs the destructors of the objects a runtime-arbitrated
/// constant's container payload holds, recursively, without releasing anything.
pub(super) const CONSTANT_SLOTS_PAYLOAD_WALK_LABEL: &str = "__rt_constant_slots_payload_dtor_walk";

/// Emits `__rt_constant_slots_payload_dtor_walk`: the recursive destructor walk for the
/// objects held inside a runtime-arbitrated (conditional) constant's container payload.
///
/// Input: x0 (ARM64) or rax (x86_64) = any managed-heap pointer. The walk dispatches on the
/// pointer's own heap kind word, so one entry covers every container shape a define() slot
/// can own: an indexed array (kind 2) walks its pointer slots, a hash (kind 3) walks its
/// occupied entries, a Mixed cell (kind 5) dispatches on the boxed value tag, and an object
/// or throwable (kinds 4 and 6) runs its `__destruct` through `__rt_call_object_destructor`
/// and drops the in-progress guard the helper leaves, exactly like the direct-object path of
/// `__rt_constant_slots_call_destructors`. Nested containers recurse through the same entry.
///
/// Like php-src's `zend_call_destructors()`, the walk only CALLS destructors: the helper
/// marks each object called (kind bit 14) before user code and never frees, so the container
/// keeps owning every payload, the constant stays defined and readable for everything that
/// runs afterwards, and the later release pass frees without re-running anything (the free
/// path reaches the same helper, which no-ops on the called-mark). Output a destructor
/// buffers is therefore still open when the request's final output flush runs, and an output
/// handler callback the drain invokes still sees the constant defined, as php-src keeps the
/// constant table registered through `php_output_end_all`.
///
/// Kinds the walk deliberately does not enter: strings (no destructor), callable descriptors
/// and reference cells (their captures run at release time — documented residual), resources
/// (native handles, no PHP `__destruct`) and raw/unknown blocks. Null, foreign and static
/// pointers are no-ops (heap-range validation on ARM64, heap-magic validation on x86_64).
/// The walk is idempotent: the helper's called-mark makes a repeated visit a no-op, and the
/// container visited-mark ([`CONSTANT_SLOTS_WALK_VISITED_BIT`]) makes each distinct shared
/// container be walked once, keeping the work linear on copy-on-write diamond graphs.
pub(super) fn emit_constant_slots_payload_dtor_walk(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_constant_slots_payload_dtor_walk_x86_64(emitter);
        return;
    }
    emitter.blank();
    emitter.comment("--- runtime: constant payload destructor walk (runtime-arbitrated defines) ---");
    emitter.label_global(CONSTANT_SLOTS_PAYLOAD_WALK_LABEL);
    abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("str x0, [sp, #0]");                                    // save the payload pointer across nested calls
    // -- null and heap-range validation, mirroring __rt_decref_any --
    emitter.instruction("cbz x0, __rt_constant_slots_payload_walk_done");       // skip null payloads immediately
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("cmp x0, x9");                                          // is the pointer below the heap buffer?
    emitter.instruction("b.lo __rt_constant_slots_payload_walk_done");          // non-heap values own nothing here
    abi::emit_symbol_address(emitter, "x10", "_heap_off");
    emitter.instruction("ldr x10, [x10]");                                      // load the current heap offset
    emitter.instruction("add x10, x9, x10");                                    // compute the current heap end
    emitter.instruction("cmp x0, x10");                                         // is the pointer at or beyond the heap end?
    emitter.instruction("b.hs __rt_constant_slots_payload_walk_done");          // skip invalid or non-heap pointers
    // -- dispatch on the low-byte heap kind of the pointer's own header --
    emitter.instruction("ldr x11, [x0, #-8]");                                  // load the full 64-bit kind word from the heap header
    emitter.instruction("and x12, x11, #0xff");                                 // isolate the low-byte heap kind tag
    emitter.instruction("cmp x12, #4");                                         // is this an object instance?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_object");        // run its destructor (leaves need no visited mark)
    emitter.instruction("cmp x12, #6");                                         // is this a throwable object?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_object");        // run its destructor too
    emitter.instruction("cmp x12, #2");                                         // is this an indexed array?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_mark");          // containers take the visited-mark check
    emitter.instruction("cmp x12, #3");                                         // is this an associative hash?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_mark");          // containers take the visited-mark check
    emitter.instruction("cmp x12, #5");                                         // is this a boxed Mixed cell?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_mark");          // containers take the visited-mark check
    emitter.instruction("b __rt_constant_slots_payload_walk_done");             // strings, descriptors and raw blocks own no reachable destructor
    // -- visited mark: shared COW containers are walked once per distinct storage --
    emitter.label("__rt_constant_slots_payload_walk_mark");
    emitter.instruction(&format!("tbz x11, #{}, __rt_constant_slots_payload_walk_mark_set", CONSTANT_SLOTS_WALK_VISITED_BIT)); // not yet visited → set the mark and dispatch
    emitter.instruction("b __rt_constant_slots_payload_walk_done");             // already visited → skip the whole subtree
    emitter.label("__rt_constant_slots_payload_walk_mark_set");
    emitter.instruction(&format!("orr x11, x11, #0x{:x}", 1u32 << CONSTANT_SLOTS_WALK_VISITED_BIT)); // publish the visited mark in the kind word
    emitter.instruction("str x11, [x0, #-8]");                                  // persist the marked kind word
    emitter.instruction("and x12, x11, #0xff");                                 // re-isolate the kind tag for the arm dispatch
    emitter.instruction("cmp x12, #2");                                         // is this an indexed array?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_array");         // walk its pointer slots
    emitter.instruction("cmp x12, #3");                                         // is this an associative hash?
    emitter.instruction("b.eq __rt_constant_slots_payload_walk_hash");          // walk its occupied entries
    emitter.instruction("b __rt_constant_slots_payload_walk_mixed");            // the remaining marked kind is a Mixed cell
    // -- indexed array: walk the pointer slots of heap-child value types 4 through 7 --
    emitter.label("__rt_constant_slots_payload_walk_array");
    emitter.instruction("ldr x9, [x0, #-8]");                                   // reload the full kind word for the packed value type
    emitter.instruction("lsr x9, x9, #8");                                      // move the packed array value_type tag into the low bits
    emitter.instruction("and x9, x9, #0x7f");                                   // isolate the value_type tag without the COW flag
    emitter.instruction("cmp x9, #4");                                          // below 4: scalar or string slots hold no object
    emitter.instruction("b.lo __rt_constant_slots_payload_walk_done");          // skip scalar and string arrays
    emitter.instruction("cmp x9, #7");                                          // above 7: callable descriptors run at release time
    emitter.instruction("b.hi __rt_constant_slots_payload_walk_done");          // skip descriptor arrays (documented residual)
    emitter.instruction("ldr x9, [x0]");                                        // load the array length
    emitter.instruction("str x9, [sp, #8]");                                    // save the length for the loop
    emitter.instruction("str xzr, [sp, #16]");                                  // initialize the loop index to zero
    emitter.label("__rt_constant_slots_payload_walk_array_loop");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the loop index
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the length
    emitter.instruction("cmp x10, x11");                                        // index >= length?
    emitter.instruction("b.ge __rt_constant_slots_payload_walk_done");          // every slot visited
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the array pointer
    emitter.instruction("add x12, x10, #3");                                    // scale (index + 3) * 8 = index * 8 + 24, skipping the header
    emitter.instruction("ldr x0, [x0, x12, lsl #3]");                           // load the child pointer from the pointer-sized slot
    emitter.instruction("cbz x0, __rt_constant_slots_payload_walk_array_next"); // skip empty slots
    emitter.instruction("bl __rt_constant_slots_payload_dtor_walk");            // recurse into the child payload
    emitter.label("__rt_constant_slots_payload_walk_array_next");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the loop index
    emitter.instruction("add x10, x10, #1");                                    // advance to the next slot
    emitter.instruction("str x10, [sp, #16]");                                  // save the updated index
    emitter.instruction("b __rt_constant_slots_payload_walk_array_loop");       // continue with the next slot
    // -- hash: walk the occupied entries whose value tag carries a heap child --
    emitter.label("__rt_constant_slots_payload_walk_hash");
    emitter.instruction("ldr x9, [x0, #8]");                                    // load the table capacity
    emitter.instruction("str x9, [sp, #8]");                                    // save the capacity for the loop
    emitter.instruction("str xzr, [sp, #16]");                                  // initialize the loop index to zero
    emitter.label("__rt_constant_slots_payload_walk_hash_loop");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the loop index
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the capacity
    emitter.instruction("cmp x10, x11");                                        // index >= capacity?
    emitter.instruction("b.ge __rt_constant_slots_payload_walk_done");          // every slot scanned
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the hash pointer
    emitter.instruction("ldr x12, [x9, #40]");                                  // load the separate entry storage pointer
    emitter.instruction("add x12, x12, x10, lsl #6");                           // address the 64-byte entry for this index
    emitter.instruction("ldr x13, [x12]");                                      // load the occupied flag
    emitter.instruction("cmp x13, #1");                                         // is this slot occupied?
    emitter.instruction("b.ne __rt_constant_slots_payload_walk_hash_next");     // skip empty or tombstone slots
    emitter.instruction("ldr x13, [x12, #40]");                                 // load the entry's runtime value tag
    emitter.instruction("cmp x13, #4");                                         // below 4: string keys and scalars own no object
    emitter.instruction("b.lo __rt_constant_slots_payload_walk_hash_next");     // skip scalar and string values
    emitter.instruction("cmp x13, #7");                                         // above 7: descriptors and reference cells run at release
    emitter.instruction("b.hi __rt_constant_slots_payload_walk_hash_next");     // skip them (documented residual)
    emitter.instruction("ldr x0, [x12, #24]");                                  // load the heap-backed value pointer
    emitter.instruction("cbz x0, __rt_constant_slots_payload_walk_hash_next");  // skip empty values
    emitter.instruction("bl __rt_constant_slots_payload_dtor_walk");            // recurse into the value payload
    emitter.label("__rt_constant_slots_payload_walk_hash_next");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the loop index
    emitter.instruction("add x10, x10, #1");                                    // advance to the next slot
    emitter.instruction("str x10, [sp, #16]");                                  // save the updated index
    emitter.instruction("b __rt_constant_slots_payload_walk_hash_loop");        // continue scanning entries
    // -- Mixed cell: dispatch on the boxed value tag, heap-backed tags 4 through 7 --
    emitter.label("__rt_constant_slots_payload_walk_mixed");
    emitter.instruction("ldr x9, [x0]");                                        // load the boxed runtime value tag
    emitter.instruction("cmp x9, #4");                                          // below 4: strings and scalars own no object
    emitter.instruction("b.lo __rt_constant_slots_payload_walk_done");          // skip scalar and string cells
    emitter.instruction("cmp x9, #7");                                          // above 7: resources and descriptors run at release
    emitter.instruction("b.hi __rt_constant_slots_payload_walk_done");          // skip them (documented residual)
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the boxed heap child pointer
    emitter.instruction("cbz x0, __rt_constant_slots_payload_walk_done");       // skip empty cells
    emitter.instruction("bl __rt_constant_slots_payload_dtor_walk");            // recurse into the child payload
    emitter.instruction("b __rt_constant_slots_payload_walk_done");             // the cell itself owns no destructor
    // -- object or throwable: run the destructor, then drop the in-progress guard --
    emitter.label("__rt_constant_slots_payload_walk_object");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer for the helper
    emitter.instruction("bl __rt_call_object_destructor");                      // mark called, run user code, never free
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the object pointer after the call
    emitter.instruction("cbz x0, __rt_constant_slots_payload_walk_done");       // skip a null receiver defensively
    emitter.instruction("ldr w9, [x0, #-12]");                                  // load the refcount word carrying the in-progress guard
    emitter.instruction("and w9, w9, #0x7fffffff");                             // drop the guard bit, keep the real owner count
    emitter.instruction("str w9, [x0, #-12]");                                  // persist the restored refcount word
    emitter.label("__rt_constant_slots_payload_walk_done");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Emits the x86_64 variant of `__rt_constant_slots_payload_dtor_walk`.
///
/// Same contract as the ARM64 walk: input rax = any managed-heap pointer, kind-dispatched
/// recursive destructor calls without releasing. x86_64 heap headers carry the heap magic in
/// the high 32 bits of the kind word, so foreign and static pointers fail the magic check and
/// no-op; `__rt_call_object_destructor` takes its receiver in rdi on this target.
fn emit_constant_slots_payload_dtor_walk_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: constant payload destructor walk (runtime-arbitrated defines) ---");
    emitter.label_global(CONSTANT_SLOTS_PAYLOAD_WALK_LABEL);
    abi::emit_frame_prologue(emitter, 64);
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the payload pointer across nested calls
    // -- null and heap-magic validation, mirroring the x86_64 deep-free walkers --
    emitter.instruction("test rax, rax");                                       // skip null payloads immediately
    emitter.instruction("jz __rt_constant_slots_payload_walk_done");            // null payloads own nothing here
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // load the stamped heap kind word
    emitter.instruction("mov r11, r10");                                        // preserve the full word before isolating the marker
    emitter.instruction("shr r11, 32");                                         // isolate the high-word heap magic marker
    emitter.instruction(&format!("cmp r11d, 0x{:x}", crate::codegen_support::sentinels::X86_64_HEAP_MAGIC_HI32)); // reject foreign pointers without the elephc heap marker
    emitter.instruction("jne __rt_constant_slots_payload_walk_done");           // only elephc-owned payloads participate
    emitter.instruction("mov r11, r10");                                        // keep the full kind word for the visited mark
    emitter.instruction("and r11, 0xff");                                       // isolate the low-byte heap kind tag
    // -- dispatch on the low-byte heap kind of the pointer's own header --
    emitter.instruction("cmp r11, 4");                                          // is this an object instance?
    emitter.instruction("je __rt_constant_slots_payload_walk_object");          // run its destructor (leaves need no visited mark)
    emitter.instruction("cmp r11, 6");                                          // is this a throwable object?
    emitter.instruction("je __rt_constant_slots_payload_walk_object");          // run its destructor too
    emitter.instruction("cmp r11, 2");                                          // is this an indexed array?
    emitter.instruction("je __rt_constant_slots_payload_walk_mark");            // containers take the visited-mark check
    emitter.instruction("cmp r11, 3");                                          // is this an associative hash?
    emitter.instruction("je __rt_constant_slots_payload_walk_mark");            // containers take the visited-mark check
    emitter.instruction("cmp r11, 5");                                          // is this a boxed Mixed cell?
    emitter.instruction("je __rt_constant_slots_payload_walk_mark");            // containers take the visited-mark check
    emitter.instruction("jmp __rt_constant_slots_payload_walk_done");           // strings, descriptors and raw blocks own no reachable destructor
    // -- visited mark: shared COW containers are walked once per distinct storage --
    emitter.label("__rt_constant_slots_payload_walk_mark");
    emitter.instruction(&format!("test r10, 0x{:x}", 1u32 << CONSTANT_SLOTS_WALK_VISITED_BIT)); // already visited this container?
    emitter.instruction("jnz __rt_constant_slots_payload_walk_done");           // skip the whole subtree
    emitter.instruction(&format!("or r10, 0x{:x}", 1u32 << CONSTANT_SLOTS_WALK_VISITED_BIT)); // publish the visited mark in the kind word
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // persist the marked kind word
    emitter.instruction("and r10, 0xff");                                       // re-isolate the kind tag for the arm dispatch
    emitter.instruction("cmp r10, 2");                                          // is this an indexed array?
    emitter.instruction("je __rt_constant_slots_payload_walk_array");           // walk its pointer slots
    emitter.instruction("cmp r10, 3");                                          // is this an associative hash?
    emitter.instruction("je __rt_constant_slots_payload_walk_hash");            // walk its occupied entries
    emitter.instruction("jmp __rt_constant_slots_payload_walk_mixed");          // the remaining marked kind is a Mixed cell
    // -- indexed array: walk the pointer slots of heap-child value types 4 through 7 --
    emitter.label("__rt_constant_slots_payload_walk_array");
    emitter.instruction("mov rcx, QWORD PTR [rax - 8]");                        // reload the stamped kind word for the packed value type
    emitter.instruction("shr rcx, 8");                                          // move the packed array value_type tag into the low bits
    emitter.instruction("and ecx, 0x7f");                                       // isolate the value_type tag without the COW flag
    emitter.instruction("cmp ecx, 4");                                          // below 4: scalar or string slots hold no object
    emitter.instruction("jb __rt_constant_slots_payload_walk_done");            // skip scalar and string arrays
    emitter.instruction("cmp ecx, 7");                                          // above 7: callable descriptors run at release time
    emitter.instruction("ja __rt_constant_slots_payload_walk_done");            // skip descriptor arrays (documented residual)
    emitter.instruction("mov r10, QWORD PTR [rax]");                            // load the array length
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the length for the loop
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // initialize the loop index to zero
    emitter.label("__rt_constant_slots_payload_walk_array_loop");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the loop index
    emitter.instruction("cmp r10, QWORD PTR [rbp - 16]");                       // index >= length?
    emitter.instruction("jae __rt_constant_slots_payload_walk_done");           // every slot visited
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the array pointer
    emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8 + 24]");             // load the child pointer from the pointer-sized slot
    emitter.instruction("test rax, rax");                                       // skip empty slots
    emitter.instruction("jz __rt_constant_slots_payload_walk_array_next");      // branch over the recursive call
    emitter.instruction("call __rt_constant_slots_payload_dtor_walk");          // recurse into the child payload
    emitter.label("__rt_constant_slots_payload_walk_array_next");
    emitter.instruction("add QWORD PTR [rbp - 24], 1");                         // advance to the next slot
    emitter.instruction("jmp __rt_constant_slots_payload_walk_array_loop");     // continue with the next slot
    // -- hash: walk the occupied entries whose value tag carries a heap child --
    emitter.label("__rt_constant_slots_payload_walk_hash");
    emitter.instruction("mov r10, QWORD PTR [rax + 8]");                        // load the table capacity
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the capacity for the loop
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // initialize the loop index to zero
    emitter.label("__rt_constant_slots_payload_walk_hash_loop");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the loop index
    emitter.instruction("cmp r10, QWORD PTR [rbp - 16]");                       // index >= capacity?
    emitter.instruction("jae __rt_constant_slots_payload_walk_done");           // every slot scanned
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the hash pointer
    emitter.instruction("mov rcx, r10");                                        // copy the index for scaling
    emitter.instruction("shl rcx, 6");                                          // scale to the 64-byte entry size
    emitter.instruction("add rcx, QWORD PTR [r11 + 40]");                       // address the entry in the separate storage
    emitter.instruction("cmp QWORD PTR [rcx], 1");                              // is this slot occupied?
    emitter.instruction("jne __rt_constant_slots_payload_walk_hash_next");      // skip empty or tombstone slots
    emitter.instruction("mov rdx, QWORD PTR [rcx + 40]");                       // load the entry's runtime value tag
    emitter.instruction("cmp rdx, 4");                                          // below 4: string keys and scalars own no object
    emitter.instruction("jb __rt_constant_slots_payload_walk_hash_next");       // skip scalar and string values
    emitter.instruction("cmp rdx, 7");                                          // above 7: descriptors and reference cells run at release
    emitter.instruction("ja __rt_constant_slots_payload_walk_hash_next");       // skip them (documented residual)
    emitter.instruction("mov rax, QWORD PTR [rcx + 24]");                       // load the heap-backed value pointer
    emitter.instruction("test rax, rax");                                       // skip empty values
    emitter.instruction("jz __rt_constant_slots_payload_walk_hash_next");       // branch over the recursive call
    emitter.instruction("call __rt_constant_slots_payload_dtor_walk");          // recurse into the value payload
    emitter.label("__rt_constant_slots_payload_walk_hash_next");
    emitter.instruction("add QWORD PTR [rbp - 24], 1");                         // advance to the next slot
    emitter.instruction("jmp __rt_constant_slots_payload_walk_hash_loop");      // continue scanning entries
    // -- Mixed cell: dispatch on the boxed value tag, heap-backed tags 4 through 7 --
    emitter.label("__rt_constant_slots_payload_walk_mixed");
    emitter.instruction("mov rcx, QWORD PTR [rax]");                            // load the boxed runtime value tag
    emitter.instruction("cmp rcx, 4");                                          // below 4: strings and scalars own no object
    emitter.instruction("jb __rt_constant_slots_payload_walk_done");            // skip scalar and string cells
    emitter.instruction("cmp rcx, 7");                                          // above 7: resources and descriptors run at release
    emitter.instruction("ja __rt_constant_slots_payload_walk_done");            // skip them (documented residual)
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // load the boxed heap child pointer
    emitter.instruction("test rax, rax");                                       // skip empty cells
    emitter.instruction("jz __rt_constant_slots_payload_walk_done");            // branch over the recursive call
    emitter.instruction("call __rt_constant_slots_payload_dtor_walk");          // recurse into the child payload
    emitter.instruction("jmp __rt_constant_slots_payload_walk_done");           // the cell itself owns no destructor
    // -- object or throwable: run the destructor, then drop the in-progress guard --
    emitter.label("__rt_constant_slots_payload_walk_object");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the receiver in the first argument register
    emitter.instruction("call __rt_call_object_destructor");                    // mark called, run user code, never free
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the object pointer after the call
    emitter.instruction("test rax, rax");                                       // skip a null receiver defensively
    emitter.instruction("jz __rt_constant_slots_payload_walk_done");            // branch over the guard drop
    emitter.instruction("and DWORD PTR [rax - 12], 0x7fffffff");                // drop the guard bit, keep the real owner count
    emitter.label("__rt_constant_slots_payload_walk_done");
    abi::emit_frame_restore(emitter, 64);
    abi::emit_return(emitter);
}

/// Label of the routine running the destructors of runtime-arbitrated constant objects.
pub(super) const CONSTANT_SLOTS_DTOR_LABEL: &str = "__rt_constant_slots_call_destructors";

/// Emits `__rt_constant_slots_call_destructors`: runs the PHP `__destruct` of every
/// runtime-arbitrated (conditional) constant slot that owns a reachable object payload,
/// through the `__rt_call_object_destructor` helper, without releasing the payload.
///
/// This is the native analog of php-src's `zend_call_destructors()`: the helper marks the
/// destructor as called in the object header (kind bit 14) before invoking user code, so the
/// destructor runs exactly once no matter how many shutdown paths pass through here, and it
/// never frees the storage — the slot keeps owning the payload, so the constant stays
/// defined and readable for every destructor that runs afterwards, exactly like php-src
/// keeps the constant table registered until after the request's destructors. The helper
/// leaves its destruction-in-progress guard (refcount bit 31) set on return; the entry
/// boundary below drops it again, mirroring `__rt_object_free_deep`'s resurrection path,
/// which clears the same guard so the surviving owners release normally later.
///
/// Direct object payloads (storage tag 8) take the inline path below. Container payloads
/// (storage tag 7: array, hash or iterable; storage tag 9: genuine Mixed cell) hand their
/// pointer to `__rt_constant_slots_payload_dtor_walk`, which dispatches on the payload's own
/// heap kind and recursively runs the destructor of every object the container holds —
/// array elements, hash values, boxed children, nested containers — so those destructors
/// also run while the constant is still registered, before the request's final output
/// flush, exactly like php-src's object-store pass reaches objects held by constants.
/// Payloads that own no reachable object (scalars, persisted strings, tagged scalars,
/// resources, raw pointers, callable descriptors) are skipped; descriptor captures and
/// reference cells still run their destructors at release time (documented residual).
/// Calls sit immediately before `__rt_constant_slots_release` in every path, after the
/// cleanups and engine drains that run the request's other destructors, so all of those
/// still see the constants defined and readable and a `define()` they attempt hits the
/// duplicate guard. The routine is idempotent: a zeroed flag skips the slot, and the
/// helper's called-mark makes a repeated call on a live slot a no-op.
pub(super) fn emit_constant_slots_call_destructors(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment("--- runtime: constant slots call destructors (runtime-arbitrated defines) ---");
    emitter.label_global(CONSTANT_SLOTS_DTOR_LABEL);
    abi::emit_frame_prologue(emitter, 32);
    let mut label_n = 0usize;
    let mut next_label = |prefix: &str| {
        label_n += 1;
        format!("__rt_constant_slots_dtor_{}_{}", prefix, label_n)
    };
    // Sorted so the emitted routine is deterministic across compiler runs (the module
    // carries the names in a HashSet).
    let mut names: Vec<&String> = module.conditional_constant_names.iter().collect();
    names.sort();
    for name in names {
        let flag = define_seen_symbol(name);
        let slot = ir_global_symbol(&constant_storage_name(name));
        // A name whose compiled define never emitted the slot owns nothing to destruct;
        // referencing the symbol here would fail to link.
        if !data.has_comm(&slot) {
            continue;
        }
        let skip = next_label("skip");
        let container = next_label("container");
        let direct = next_label("direct");
        let result = abi::int_result_reg(emitter);
        emitter.comment(&format!("call destructor of constant slot {name}"));
        // Flag clear, or a payload that owns no reachable object: nothing to destruct here.
        abi::emit_load_symbol_to_reg(emitter, result, &flag, 0);
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cmp {}, #8", result));            // compare the storage tag with the object tag
                emitter.instruction(&format!("b.eq {}", direct));               // direct object payloads take the inline path below
                emitter.instruction(&format!("cmp {}, #7", result));            // compare the storage tag with the container tag
                emitter.instruction(&format!("b.eq {}", container));            // array payloads take the recursive walk
                emitter.instruction(&format!("cmp {}, #9", result));            // compare the storage tag with the Mixed cell tag
                emitter.instruction(&format!("b.eq {}", container));            // boxed payloads take the recursive walk too
                emitter.instruction(&format!("b {}", skip));                    // scalar, string and raw payloads own no reachable destructor
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("cmp {}, 8", result));             // compare the storage tag with the object tag
                emitter.instruction(&format!("je {}", direct));                 // direct object payloads take the inline path below
                emitter.instruction(&format!("cmp {}, 7", result));             // compare the storage tag with the container tag
                emitter.instruction(&format!("je {}", container));              // array payloads take the recursive walk
                emitter.instruction(&format!("cmp {}, 9", result));             // compare the storage tag with the Mixed cell tag
                emitter.instruction(&format!("je {}", container));              // boxed payloads take the recursive walk too
                emitter.instruction(&format!("jmp {}", skip));                  // scalar, string and raw payloads own no reachable destructor
            }
        }
        emitter.label(&container);
        // Container payload (array, hash or Mixed cell): the shared walk dispatches on the
        // payload's own heap kind and recursively runs every reachable object destructor.
        abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);                // load the stored container pointer as the walk input
        abi::emit_call_label(emitter, CONSTANT_SLOTS_PAYLOAD_WALK_LABEL);       // recurse through the payload without releasing
        abi::emit_jump(emitter, &skip);
        emitter.label(&direct);
        // Run the class's __destruct with the receiver borrowed; the helper marks the call
        // in the object header first, so it runs exactly once and never frees the storage.
        abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);
        if emitter.target.arch == Arch::X86_64 {
            emitter.instruction(&format!("mov {}, {}", abi::int_arg_reg_name(emitter.target, 0), result)); // pass the receiver in the first argument register
        }
        abi::emit_call_label(emitter, "__rt_call_object_destructor");
        // Drop the destruction-in-progress guard the helper left in the refcount word, so
        // the slot's own release decrements a plain count again; null receivers never
        // reached the helper body and have no guard to drop.
        abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("cbz {}, {}", result, skip));      // skip a null receiver defensively
                emitter.instruction(&format!("ldr w9, [{}, #-12]", result));    // load the refcount word carrying the in-progress guard
                emitter.instruction("and w9, w9, #0x7fffffff");                 // drop the guard bit, keep the real owner count
                emitter.instruction(&format!("str w9, [{}, #-12]", result));    // persist the restored refcount word
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("test {}, {}", result, result));   // skip a null receiver defensively
                emitter.instruction(&format!("jz {}", skip));                   // branch over the guard drop for null receivers
                emitter.instruction(&format!("and DWORD PTR [{0} - 12], 0x7fffffff", result)); // drop the guard bit, keep the real owner count
            }
        }
        emitter.label(&skip);
    }
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Label of the routine releasing the payloads that runtime-arbitrated constant slots own.
pub(super) const CONSTANT_SLOTS_RELEASE_LABEL: &str = "__rt_constant_slots_release";

/// Returns the storage symbols of the runtime-arbitrated (conditional) constant slots.
///
/// The generic global cleanups walk `data.global_names` and would release a fetched
/// conditional slot through the untyped Mixed decref before this module's release routine
/// runs, freeing an object payload without running its destructor. Both cleanups skip the
/// symbols in this set; `__rt_constant_slots_release` is their only releaser.
pub(super) fn conditional_constant_slot_symbols(module: &Module) -> std::collections::HashSet<String> {
    module
        .conditional_constant_names
        .iter()
        .map(|name| ir_global_symbol(&constant_storage_name(name)))
        .collect()
}

/// Emits `__rt_constant_slots_release`: releases the payload each runtime-arbitrated
/// (conditional) constant slot owns, dispatching on the storage tag the define() flag word
/// carries, then zeroes the slot and the flag.
///
/// `lower_define` retains refcounted payloads and persists strings for these names only,
/// because their fetches read the slot through the flag-tag dispatch after the call frame
/// has released its operand owner. Without this routine the retained payload would stay
/// live until the arena dies: heap-debug reports a leak and an object's destructor never
/// runs, where PHP destroys constants at request shutdown. The release helpers are the same
/// typed ones the epilogue cleanups use, so a destructor runs while the frame is alive.
///
/// Calls sit immediately after `__rt_constant_slots_call_destructors` in every path, which
/// itself sits after the cleanups and engine drains that run the request's other
/// destructors (the generic global cleanup, static properties, tick release, cycle
/// collection, eval context, hosting tables, extern callbacks, the mbstring deferred-capture
/// drain and the stream registry in the main epilogue; the roots, static, shutdown-function,
/// tick and cycle cleanups plus the mbstring drain in `__rt_web_reset`; the roots, tick,
/// eval-context, output-flush and assert releases in the web handler epilogue). Every one of
/// those destructors therefore still sees the constants defined and readable, and a
/// `define()` it attempts hits the duplicate guard instead of succeeding against a cleared
/// flag. The generic cleanups skip these slots (see [`conditional_constant_slot_symbols`])
/// so this routine stays their only releaser, and each path re-runs its global/roots sweep
/// once after the release to collect globals written by the destructors the two routines
/// ran (php-src collects such writes in the symbol-table cleanup that follows every
/// destructor). In `__rt_web_reset` the calls still precede the request-local words zeroing,
/// which retires the flags, and the final state clears, so destructors they run cannot leave
/// state surviving the arena reset. Both routines are idempotent: a zeroed flag skips the
/// slot, and the destructor helper's called-mark makes a repeated destructor call a no-op.
pub(super) fn emit_constant_slots_release_routine(emitter: &mut Emitter, module: &Module, data: &DataSection) {
    if emitter.target.arch == Arch::AArch64 {
        emitter.raw(".align 2");
    }
    emitter.blank();
    emitter.comment("--- runtime: constant slots release (runtime-arbitrated defines) ---");
    emitter.label_global(CONSTANT_SLOTS_RELEASE_LABEL);
    abi::emit_frame_prologue(emitter, 32);
    let mut label_n = 0usize;
    let mut next_label = |prefix: &str| {
        label_n += 1;
        format!("__rt_constant_slots_release_{}_{}", prefix, label_n)
    };
    // Sorted so the emitted routine is deterministic across compiler runs (the module
    // carries the names in a HashSet).
    let mut names: Vec<&String> = module.conditional_constant_names.iter().collect();
    names.sort();
    for name in names {
        let flag = define_seen_symbol(name);
        let slot = ir_global_symbol(&constant_storage_name(name));
        // A name whose compiled define never emitted the slot owns nothing to release;
        // referencing the symbol here would fail to link.
        if !data.has_comm(&slot) {
            continue;
        }
        let done = next_label("done");
        let zero_word = next_label("zero_word");
        let zero_pair = next_label("zero_pair");
        emitter.comment(&format!("release constant slot {name}"));
        // Flag clear: no compiled define ran, so the slot owns nothing.
        abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), &flag, 0);
        abi::emit_branch_if_int_result_zero(emitter, &done);
        // Dispatch on the storage tag, comparing like the EIR switch lowering does.
        let result = abi::int_result_reg(emitter);
        let case_reg = abi::secondary_scratch_reg(emitter);
        let mut cases: Vec<(String, u64)> = Vec::new();
        for tag in [4u64, 6, 7, 8, 9, 11] {
            let case = next_label("case");
            abi::emit_load_int_immediate(emitter, case_reg, tag as i64);
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction(&format!("cmp {}, {}", result, case_reg)); // compare the flag tag with the case value
                    emitter.instruction(&format!("b.eq {}", case));             // branch to the matching release case
                }
                Arch::X86_64 => {
                    emitter.instruction(&format!("cmp {}, {}", result, case_reg)); // compare the flag tag with the case value
                    emitter.instruction(&format!("je {}", case));               // branch to the matching release case
                }
            }
            cases.push((case, tag));
        }
        // Scalar tags (int, bool, float, null, resource, raw pointer) own no heap payload.
        abi::emit_jump(emitter, &zero_word);
        for (case, tag) in cases {
            emitter.label(&case);
            match tag {
                // Persisted string: free the independent block the persist allocated.
                4 => {
                    abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);    // load the stored string pointer
                    abi::emit_call_label(emitter, "__rt_heap_free_safe");       // validated release of the persisted block
                    abi::emit_jump(emitter, &zero_pair);
                }
                // Tagged scalar: an inline payload/tag pair, no heap block to release.
                6 => {
                    abi::emit_jump(emitter, &zero_pair);
                }
                // Array/assoc/iterable: the heap kind decides between array and hash storage.
                7 => {
                    abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);    // load the stored container pointer
                    abi::emit_call_label(emitter, "__rt_decref_any");           // kind-dispatched container release
                    abi::emit_jump(emitter, &zero_word);
                }
                // Object: the typed release runs the destructor while the frame is alive.
                8 => {
                    abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);    // load the stored object pointer
                    abi::emit_call_label(emitter, "__rt_decref_object");        // typed release, destructor included
                    abi::emit_jump(emitter, &zero_word);
                }
                // Genuine Mixed cell: the cell owns its payload.
                9 => {
                    abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);    // load the stored cell pointer
                    abi::emit_call_label(emitter, "__rt_decref_mixed");         // cell release
                    abi::emit_jump(emitter, &zero_word);
                }
                // Callable descriptor slot.
                11 => {
                    abi::emit_load_symbol_to_reg(emitter, result, &slot, 0);    // load the stored descriptor pointer
                    abi::emit_call_label(emitter, "__rt_callable_descriptor_release"); // descriptor release
                    abi::emit_jump(emitter, &zero_word);
                }
                _ => unreachable!("tag list and match arms agree"),
            }
        }
        // String and tagged-scalar slots are sixteen bytes: clear both words.
        emitter.label(&zero_pair);
        abi::emit_store_zero_to_symbol(emitter, &slot, 0);                      // clear the slot payload word
        abi::emit_store_zero_to_symbol(emitter, &slot, 8);                      // clear the slot second word
        abi::emit_jump(emitter, &done);
        emitter.label(&zero_word);
        abi::emit_store_zero_to_symbol(emitter, &slot, 0);                      // clear the slot payload word
        emitter.label(&done);
        // Retire the flag so a repeated call (web reset backstop) no-ops.
        abi::emit_store_zero_to_symbol(emitter, &flag, 0);                      // clear the define flag word
    }
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Destroys the objects that only a reference cycle keeps alive once every root is released.
///
/// PHP destructs every object still alive at shutdown, cycles included. The epilogue
/// cleanups release locals, statics, globals and static properties, so an object
/// reachable only through a cycle is garbage by now; one explicit collection runs its
/// destructor before teardown, and a destructor throw propagates as from the cleanups.
fn emit_shutdown_cycle_collection(emitter: &mut Emitter) {
    emitter.comment("shutdown: collect cycles so their destructors run, as PHP's shutdown does");
    abi::emit_call_label(emitter, "__rt_gc_collect_cycles_explicit");
    abi::emit_load_symbol_to_reg(emitter, abi::int_result_reg(emitter), "_exc_value", 0);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_throw_current");
}

/// Retires class static owners once, finishing every property before propagating a destructor throw.
fn emit_main_static_property_cleanup(ctx: &mut FunctionContext<'_>, properties: Vec<(String, PhpType)>) {
    if properties.is_empty() { return; }
    for (symbol, php_type) in properties {
        let ty = php_type.codegen_repr();
        let done = ctx.next_label("static_property_cleanup_done");
        let result = abi::int_result_reg(ctx.emitter);
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        ctx.emitter.comment(&format!("epilogue cleanup static property {symbol}"));
        if ctx.module.required_runtime_features.native_reference_validation && ty == PhpType::Mixed {
            abi::emit_symbol_address(ctx.emitter, result, &symbol);
            abi::emit_unary_cleanup_preserving_exception(ctx.emitter,
                "__rt_reference_static_mixed_release", result);
            continue;
        }
        abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 8);
        abi::emit_load_int_immediate(ctx.emitter, scratch, crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {result}, {scratch}"));   // distinguish uninitialized typed storage from a live owner
                ctx.emitter.instruction(&format!("b.eq {done}"));               // skip properties that never acquired an owner
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {result}, {scratch}"));   // distinguish uninitialized typed storage from a live owner
                ctx.emitter.instruction(&format!("je {done}"));                 // skip properties that never acquired an owner
            }
        }
        if ty == PhpType::Str {
            abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 0);
        } else {
            abi::emit_load_symbol_to_result(ctx.emitter, &symbol, &ty);
        }
        ctx.emitter.comment("retire the static property before invoking its destructor");
        abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
        abi::emit_load_int_immediate(ctx.emitter, scratch, crate::codegen::UNINITIALIZED_TYPED_PROPERTY_SENTINEL);
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &symbol, 8);
        if ty == PhpType::Str {
            abi::emit_unary_cleanup_preserving_exception(ctx.emitter, "__rt_heap_free_safe", result);
        } else {
            abi::emit_decref_preserving_exception(ctx.emitter, &ty);
        }
        ctx.emitter.label(&done);
    }
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), "_exc_value", 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, "__rt_throw_current");
}

/// Releases initialized function static locals before process-exit diagnostics.
fn emit_main_static_local_cleanup(ctx: &mut FunctionContext<'_>) {
    let static_locals = ctx.data.static_locals().to_vec();
    for record in static_locals {
        let ty = record.php_type.codegen_repr();
        if !(matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted()) {
            continue;
        }
        let done = ctx.next_label("static_local_cleanup_done");
        ctx.emitter
            .comment(&format!("epilogue cleanup static local {}", record.symbol));
        abi::emit_load_symbol_to_reg(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            &record.init_symbol,
            0,
        );
        abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
        emit_static_symbol_value_cleanup(ctx, &record.symbol, &ty);
        abi::emit_store_zero_to_symbol(ctx.emitter, &record.symbol, 0);
        abi::emit_store_zero_to_symbol(ctx.emitter, &record.symbol, 8);
        abi::emit_store_zero_to_symbol(ctx.emitter, &record.init_symbol, 0);
        ctx.emitter.label(&done);
    }
}

/// Releases global symbol storage owned by the top-level EIR body before diagnostics.
fn emit_main_global_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    let mut globals = ctx.module.data.global_names.clone();
    // Runtime-arbitrated constant slots are released by __rt_constant_slots_release, which
    // runs after this cleanup so the destructors here still see the constants defined;
    // releasing a fetched slot here would free its payload through the untyped Mixed decref
    // without running an object's destructor.
    let constant_slots = conditional_constant_slot_symbols(ctx.module);
    // Eval exposes process globals even when no source-level global instruction names them.
    for name in ["argc", "argv"] {
        if superglobal_storage_needed(ctx, name) && !globals.iter().any(|global| global == name) {
            globals.push(name.to_string());
        }
    }
    for name in globals {
        if ctx.module.extern_globals.contains_key(&name) {
            continue;
        }
        let ty = if ctx.module.web && crate::superglobals::is_superglobal(&name) {
            crate::superglobals::superglobal_type().codegen_repr()
        } else {
            PhpType::Mixed
        };
        if !cleanup_tracked_codegen_type(&ty) {
            continue;
        }
        let symbol = ir_global_symbol(&name);
        if constant_slots.contains(&symbol) {
            continue;
        }
        if !ctx.data.has_comm(&symbol) {
            continue;
        }
        ctx.emitter.comment(&format!("epilogue cleanup global ${}", name));
        emit_static_symbol_value_cleanup(ctx, &symbol, &ty);
        abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
        if ty == PhpType::Str {
            abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 8);
        }
    }
}

/// Releases the refcounted value stored in a static-local symbol.
fn emit_static_symbol_value_cleanup(ctx: &mut FunctionContext<'_>, symbol: &str, ty: &PhpType) {
    match ty {
        PhpType::Str => {
            abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), symbol, 0);
            abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        }
        PhpType::Callable => {
            abi::emit_load_symbol_to_result(ctx.emitter, symbol, ty);
            abi::emit_decref_if_refcounted(ctx.emitter, ty);
        }
        other if other.is_refcounted() => {
            abi::emit_load_symbol_to_result(ctx.emitter, symbol, other);
            abi::emit_decref_if_refcounted(ctx.emitter, other);
        }
        _ => {}
    }
}

/// Emits the C-callable `--web` top-level handler prologue.
///
/// Mirrors `emit_main_prologue` but labels the body `_elephc_web_handler` (a
/// C-ABI `extern "C" fn()`) and never stores argc/argv. At `handler()` entry
/// those registers are not the OS-provided values — the process-entry stub
/// stores them to `_global_argc`/`_global_argv` once before calling the bridge,
/// so the handler must not overwrite them. Consequently `$argc`/`$argv` are not
/// populated inside a `--web` top-level body in Phase 1 (acceptable for echo).
pub(super) fn emit_web_handler_prologue(ctx: &mut FunctionContext<'_>) {
    if ctx.emitter.target.arch == Arch::AArch64 {
        ctx.emitter.raw(".align 2");
    }
    ctx.emitter.blank();
    ctx.emitter.label_global(WEB_HANDLER_SYMBOL);
    abi::emit_frame_prologue(ctx.emitter, ctx.frame_size);
    // The bridge calls this entry with the host C ABI. Reset and runtime helpers can use
    // registers outside the allocator's pool, so preserve host state before the first call.
    emit_callee_saved_saves(ctx);
    // Reset all process-persistent state (function static locals, refcounted
    // static property values, and `_concat_off`) BEFORE this frame captures the
    // concat base and BEFORE the body's re-run static/enum initializers, so each
    // request sees clean state. `__rt_web_reset` is generated per program after
    // every function is emitted; the call here forward-references its label.
    ctx.emitter.comment("reset per-request persistent state");
    abi::emit_call_label(ctx.emitter, "__rt_web_reset");
    if ctx.module.web_application {
        let register = abi::int_result_reg(ctx.emitter);
        abi::emit_symbol_address(ctx.emitter, register, crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_ENTRY);
        abi::emit_store_reg_to_symbol(ctx.emitter, register, crate::codegen_support::runtime::data::WEB_STREAM_CLOSE_SLOT, 0);
    }
    // A hosted PHP extension lives for the whole worker, but its request does not: the reset
    // ended the previous request (RSHUTDOWN); start this one (RINIT).
    if super::block_emit::module_hosts_php_ext(ctx.module) {
        ctx.emitter.comment("hosted PHP extensions: request startup");
        let symbol = ctx.emitter.target.extern_symbol(super::block_emit::HOSTED_REQUEST_STARTUP);
        abi::emit_call_label(ctx.emitter, &symbol);
    }
    emit_display_errors_configuration(ctx);
    emit_time_limit_configuration(ctx);
    abi::emit_call_label(ctx.emitter, "__rt_assert_reset");
    emit_opcache_configuration(ctx);
    emit_opcache_restart_boundary(ctx);
    if ctx.module.required_runtime_features.eval_bridge {
        // Under `--web` an `exit()` in eval code ends the request: the interpreter returns it
        // to the status check instead of ending the process.
        ctx.emitter.comment("eval exit() hands the request-ending unwind back to compiled code");
        let symbol = ctx.emitter.target.extern_symbol("elephc_eval_exit_unwinds");
        abi::emit_store_imm_to_symbol(ctx.emitter, &symbol, 0, 1);
    }
    capture_concat_base(ctx);
    zero_initialize_main_cleanup_locals(ctx);
    initialize_nullable_scalar_locals(ctx);
    initialize_ref_cell_state_slots(ctx);
    zero_initialize_ref_cell_owner_locals(ctx);
    zero_initialize_eval_context_locals(ctx);
    zero_initialize_eval_scope_locals(ctx);
    // Registration happens while generating the handler, before the entry stub
    // emits the inherited name table. At runtime the stub initializes the exact
    // profiler before the bridge invokes this handler.
    register_main_instr(ctx);
    emit_registered_instr_enter(ctx);
    emit_exception_activation_push(ctx, WEB_HANDLER_SYMBOL);
    emit_web_exit_handler_push(ctx);
}

/// Label the request-wide exit handler resumes at, in the `--web` handler's epilogue.
const WEB_EXIT_LANDING_LABEL: &str = "__web_handler_exit_landing";

/// Label right after the epilogue's shutdown-function call; an `exit()` inside one resumes here.
const WEB_SHUTDOWN_RESUME_LABEL: &str = "__web_handler_shutdown_resume";

/// Label right after the epilogue's main-local cleanup; an `exit()` raised by a destructor there
/// resumes here (the destructors still pending are skipped, as in php).
const WEB_CLEANUP_RESUME_LABEL: &str = "__web_handler_cleanup_resume";

/// Label of the exit landing's branch for an `exit()` raised inside one epilogue phase.
const WEB_SHUTDOWN_LANDING_LABEL: &str = "__web_handler_shutdown_exit_landing";

/// Landing stub that forgets the pending roots before resuming after the main-local cleanup.
const WEB_CLEANUP_FORGET_LABEL: &str = "__web_handler_cleanup_forget";

/// `_web_shutdown_phase` value while the registered shutdown functions run.
const WEB_PHASE_SHUTDOWN: i64 = 1;

/// `_web_shutdown_phase` value while the epilogue releases the main-local variables (destructors).
const WEB_PHASE_CLEANUP: i64 = 2;

/// Pushes the request-wide exception handler of a `--web` handler onto the handler chain.
///
/// The handler record lives in static storage (`_web_exit_handler`) because only its address
/// matters to the unwinder. It is the OLDEST handler of the request, older than the catch-all
/// that wraps the body, so an `exit()` raised after the catch-all has ended (a destructor or an
/// output callback running at request end) still lands somewhere instead of killing the
/// process. The throw helper's exit targeting stops one record short of it, so an exit inside
/// the body still lands in the catch-all and runs the session save.
fn emit_web_exit_handler_push(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.comment("push the request-wide exit handler");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x11", "_web_exit_handler");
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_exc_handler_top", 0);
            ctx.emitter.instruction("str x10, [x11]");                          // record.next = the handler chain head (empty at request start)
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_exc_call_frame_top", 0);
            ctx.emitter.instruction("str x10, [x11, #8]");                      // record.activation = this handler's frame survives a landing
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_rt_diag_suppression", 0);
            ctx.emitter.instruction("str x10, [x11, #16]");                     // record.diag depth = the depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "x11", "_exc_handler_top", 0);
            ctx.emitter.instruction("add x0, x11, #24");                        // x0 = the jmp_buf inside the record
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r11", "_web_exit_handler");
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("mov QWORD PTR [r11], r10");                // record.next = the handler chain head (empty at request start)
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_exc_call_frame_top", 0);
            ctx.emitter.instruction("mov QWORD PTR [r11 + 8], r10");            // record.activation = this handler's frame survives a landing
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_rt_diag_suppression", 0);
            ctx.emitter.instruction("mov QWORD PTR [r11 + 16], r10");           // record.diag depth = the depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "r11", "_exc_handler_top", 0);
            ctx.emitter.instruction("lea rdi, [r11 + 24]");                     // rdi = the jmp_buf inside the record
        }
    }
    ctx.emitter.save_exception_handler();
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, WEB_EXIT_LANDING_LABEL);
}

/// Emits the exit landing of a `--web` handler, once, after the body and its epilogues.
///
/// The landing is where an `exit()` or an exception that no handler took ends up after the
/// request's catch-all has ended: it drops the thrown `Error`, lets the bridge tell an exit (the
/// request ends as it is) from a real failure (a 500), and returns to the bridge the way the
/// normal epilogue does, minus the local cleanup the abandoned phase may have half done.
pub(super) fn emit_web_exit_landing(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.blank();
    ctx.emitter.comment("web handler exit landing");
    ctx.emitter.label(WEB_EXIT_LANDING_LABEL);
    if !ctx.module.web_application {
        let phase = abi::int_result_reg(ctx.emitter);
        abi::emit_load_symbol_to_reg(ctx.emitter, phase, "_web_shutdown_phase", 0);
        abi::emit_branch_if_int_result_nonzero(ctx.emitter, WEB_SHUTDOWN_LANDING_LABEL);
    }
    emit_web_exit_drop_error(ctx);
    ctx.emitter.bl_c("elephc_web_handle_uncaught_exception");
    emit_web_exit_pop(ctx);
    emit_exception_activation_pop(ctx);
    emit_callee_saved_restores(ctx);
    abi::emit_frame_restore(ctx.emitter, ctx.frame_size);
    abi::emit_return(ctx.emitter);
    if !ctx.module.web_application {
        emit_web_shutdown_exit_landing(ctx);
    }
}

/// Emits the landing of an `exit()` raised inside one phase of the epilogue.
///
/// The exit ends that phase only: it drops the `Error`, tells the bridge the exit was answered,
/// re-arms the request-wide handler as the chain's only record (the runner had cleared the chain,
/// and a destructor's exit left it popped) and resumes the epilogue right after the phase that
/// was running (`_web_shutdown_phase`): after the shutdown call, after the main-local cleanup (the
/// destructors not yet run are skipped, as in php). The tail from there
/// (output flush, pg request end, time-limit release, Intl reset, counters) then runs once.
fn emit_web_shutdown_exit_landing(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.label(WEB_SHUTDOWN_LANDING_LABEL);
    emit_web_exit_drop_error(ctx);
    ctx.emitter.bl_c("elephc_web_handle_uncaught_exception");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x11", "_web_exit_handler");
            abi::emit_store_reg_to_symbol(ctx.emitter, "x11", "_exc_handler_top", 0);
            ctx.emitter.instruction("ldr x10, [x11, #16]");                     // x10 = the diagnostic-suppression depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "x10", "_rt_diag_suppression", 0);
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_web_shutdown_phase", 0);
            abi::emit_store_zero_to_symbol(ctx.emitter, "_web_shutdown_phase", 0);
            ctx.emitter.instruction(&format!("cmp x10, #{WEB_PHASE_CLEANUP}")); // was the main-local cleanup running?
            ctx.emitter.instruction(&format!("b.eq {WEB_CLEANUP_FORGET_LABEL}")); // yes: forget the pending roots, then resume after it
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r11", "_web_exit_handler");
            abi::emit_store_reg_to_symbol(ctx.emitter, "r11", "_exc_handler_top", 0);
            ctx.emitter.instruction("mov r10, QWORD PTR [r11 + 16]");           // r10 = the diagnostic-suppression depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "r10", "_rt_diag_suppression", 0);
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_web_shutdown_phase", 0);
            abi::emit_store_zero_to_symbol(ctx.emitter, "_web_shutdown_phase", 0);
            ctx.emitter.instruction(&format!("cmp r10, {WEB_PHASE_CLEANUP}"));  // was the main-local cleanup running?
            ctx.emitter.instruction(&format!("je {WEB_CLEANUP_FORGET_LABEL}")); // yes: forget the pending roots, then resume after it
        }
    }
    abi::emit_jump(ctx.emitter, WEB_SHUTDOWN_RESUME_LABEL);
    // A destructor's exit skips the destructors still pending, as in php: zero the static locals,
    // globals and tick functions without releasing them, or their destructors would run in the
    // next request.
    ctx.emitter.label(WEB_CLEANUP_FORGET_LABEL);
    abi::emit_call_label(ctx.emitter, "__rt_web_forget_roots");
    for symbol in crate::codegen_support::runtime::TICK_WORDS {
        abi::emit_store_zero_to_symbol(ctx.emitter, symbol, 0);
    }
    abi::emit_jump(ctx.emitter, WEB_CLEANUP_RESUME_LABEL);
}

/// Releases the `Error` an `exit()` left in `_exc_value` and clears the slot and the ob guard.
fn emit_web_exit_drop_error(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x0", "_exc_value", 0);
            ctx.emitter.instruction("cbz x0, 1f");                              // nothing was thrown: nothing to release
            ctx.emitter.instruction("bl __rt_decref_any");                      // release the Error an exit() raised
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "rax", "_exc_value", 0);
            ctx.emitter.instruction("test rax, rax");                           // was an exception value left behind?
            ctx.emitter.instruction("jz 1f");                                   // nothing was thrown: nothing to release
            ctx.emitter.instruction("call __rt_decref_any");                    // release the Error an exit() raised
            ctx.emitter.label("1");
        }
    }
    abi::emit_store_zero_to_symbol(ctx.emitter, "_exc_value", 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, "_ob_flushing", 0);
}

/// Pops the request-wide exit handler: the chain head and the diagnostic depth go back to what
/// they were before the handler pushed it.
fn emit_web_exit_pop(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x11", "_web_exit_handler");
            ctx.emitter.instruction("ldr x10, [x11]");                          // x10 = the handler that was current before the request
            abi::emit_store_reg_to_symbol(ctx.emitter, "x10", "_exc_handler_top", 0);
            ctx.emitter.instruction("ldr x10, [x11, #16]");                     // x10 = the diagnostic-suppression depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "x10", "_rt_diag_suppression", 0);
            ctx.emitter.instruction("str xzr, [x11, #8]");                      // retire the record: its handler frame is about to return, no exit may land in it
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r11", "_web_exit_handler");
            ctx.emitter.instruction("mov r10, QWORD PTR [r11]");                // r10 = the handler that was current before the request
            abi::emit_store_reg_to_symbol(ctx.emitter, "r10", "_exc_handler_top", 0);
            ctx.emitter.instruction("mov r10, QWORD PTR [r11 + 16]");           // r10 = the diagnostic-suppression depth at request start
            abi::emit_store_reg_to_symbol(ctx.emitter, "r10", "_rt_diag_suppression", 0);
            ctx.emitter.instruction("mov QWORD PTR [r11 + 8], 0");              // retire the record: its handler frame is about to return, no exit may land in it
        }
    }
}

/// Installs php's compiled `display_errors` mode for the diagnostic writer.
///
/// Runs before any startup diagnostic (the mbstring startup call can already warn): the
/// mode decides whether that display copy renders through the output layer (the CLI
/// default), goes to stderr, or is suppressed.
fn emit_display_errors_configuration(ctx: &mut FunctionContext<'_>) {
    let mode = crate::codegen_support::display_errors_mode();
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r11",
    };
    ctx.emitter.comment("install the compiled display_errors mode");
    abi::emit_load_int_immediate(ctx.emitter, scratch, mode as i64);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_rt_display_errors", 0);
}

/// Selects the CPU timer behind `max_execution_time` and arms the startup value.
///
/// php-src arms `max_execution_time` at request startup with `ITIMER_PROF`. A program arms it
/// in main's prologue, a `--web` worker in the handler prologue of every request, which the
/// handler epilogue disarms again. A `--with-monitoring` build's sampler owns `ITIMER_PROF`,
/// so the limit runs on `ITIMER_VIRTUAL` there, which counts user time only. Libraries and
/// `--web-lifecycle=application` arm nothing: the timer and its signal belong to the host
/// process, and an application worker has no per-request PHP prologue to restart it.
fn emit_time_limit_configuration(ctx: &mut FunctionContext<'_>) {
    if ctx.emitter.cdylib_boundary || ctx.module.web_application {
        return;
    }
    let mode = if ctx.shared.probe_table.is_some() {
        crate::codegen_support::runtime::TIME_LIMIT_MODE_VIRTUAL
    } else {
        crate::codegen_support::runtime::TIME_LIMIT_MODE_PROF
    };
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r11",
    };
    ctx.emitter.comment("select the max_execution_time CPU timer");
    abi::emit_load_int_immediate(ctx.emitter, scratch, mode);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, crate::codegen_support::runtime::TIME_LIMIT_WORDS[3], 0);
    let seconds = crate::codegen_support::startup_time_limit_seconds();
    if seconds > 0 {
        ctx.emitter.comment("arm the startup max_execution_time");
        let argument = abi::int_arg_reg_name(ctx.emitter.target, 0);
        abi::emit_load_int_immediate(ctx.emitter, argument, seconds);
        abi::emit_call_label(ctx.emitter, "__rt_time_limit_arm");
    }
}

/// Installs the compiled OPcache configuration before any of the program's code runs.
///
/// php-src configures OPcache during module startup, so every directive is in force for the
/// first statement. elephc installed it lazily at the first `ensure_eval_context` instead,
/// which made the ANSWER depend on program order: `opcache_compile_file()` returned `false`
/// before the program's first `eval()` and `true` after it, and
/// `opcache_get_configuration()['blacklist']` was `[]` then populated — same binary, same
/// directives, two answers decided by where the call happened to sit.
///
/// Emitted only when the binary links the eval bridge, so pay-for-use is unchanged: without
/// one there is no runtime cache to configure and every `rt_*` call folds away anyway.
///
/// Under `--web` this runs per request rather than once. The call is a setter over
/// compile-time constants, so re-installing is idempotent, and putting it in the handler
/// prologue is what guarantees a recycled worker starts configured.
fn emit_opcache_configuration(ctx: &mut FunctionContext<'_>) {
    if !ctx.module.required_runtime_features.eval_bridge {
        return;
    }
    ctx.emitter
        .comment("install the compiled OPcache configuration (php-src does this at startup)");
    crate::codegen::lower_inst::builtins::configure_eval_opcache(ctx);
}

/// Runs `opcache.preload`'s top-level code ONCE, here in the master, before serving starts.
///
/// php-src runs preload during startup, before any request exists. elephc's `--web` top-level
/// body IS the per-request handler, so the preload's statements used to execute inside the
/// FIRST request of every worker — and again after each `--max-requests` recycle. MEASURED on
/// reference `php -S`: the preload's output goes to the server log once, no header it sets
/// reaches a response, and a global it assigns reads back as `NULL` in the request. elephc put
/// all three into response 1.
///
/// `web_prelude::lift_preload_to_startup` has already moved those statements into a synthetic
/// function, leaving the preload file's DECLARATIONS at the top level where they compile into
/// the binary. This calls that function.
///
/// POSITION IS THE WHOLE FIX, in two ways that both fall out of it rather than needing code:
/// this runs in the master before `elephc_web_run` forks, so it happens once for every worker
/// rather than once per worker; and `_elephc_web_capture` is still clear, so `__rt_stdout_write`
/// takes its plain `write(1, …)` path and the output reaches the server's stdout instead of a
/// response body.
fn emit_web_preload_startup(ctx: &mut FunctionContext<'_>) -> crate::codegen::Result<()> {
    let declared = ctx
        .module
        .functions
        .iter()
        .any(|function| function.name == crate::web_prelude::PRELOAD_STARTUP_FN);
    if !declared {
        return Ok(());
    }
    // STATIC PROPERTY DEFAULTS FIRST. They are written by a runtime store into a
    // zero-initialized symbol, not baked into the data section, and the store lives in the
    // per-request HANDLER body — which runs after this stub. A preload reading
    // `SomeClass::$n` therefore saw `0` where reference sees the declared default, while
    // every request after it saw the right value. Reference initializes class statics during
    // startup, before preload runs, so seeding them here is the ordering php-src has.
    //
    // The handler still seeds them per request, and must: `__rt_web_reset` clears
    // process-persistent state between requests, so each one needs its own fresh defaults.
    // This call is the master's copy, which is what the preload reads.
    super::block_emit::emit_static_property_initializers(ctx)?;
    ctx.emitter
        .comment("run opcache.preload once, before serving (php-src does this at startup)");
    let symbol = crate::names::function_symbol(crate::web_prelude::PRELOAD_STARTUP_FN);
    abi::emit_call_label(ctx.emitter, &symbol);
    Ok(())
}

/// Emits the request-boundary call that performs a deferred `opcache_reset()`.
///
/// php-src schedules a restart and performs it at the START of the next request, so this
/// sits beside the other per-request resets rather than inside `opcache_reset()` itself.
/// A request that calls `opcache_reset()` therefore keeps being served by the cache, and
/// the one after it starts cold — which is what reference PHP does.
///
/// PAY-FOR-USE, the same rule the `opcache_get_status()` readers follow: a binary with no
/// eval bridge has no runtime script cache to restart, so the call is not emitted at all
/// and the interpreter archive stays unlinked.
fn emit_opcache_restart_boundary(ctx: &mut FunctionContext<'_>) {
    if !ctx.module.required_runtime_features.eval_bridge {
        return;
    }
    ctx.emitter
        .comment("apply a restart scheduled by opcache_reset() in an earlier request");
    let symbol = ctx
        .emitter
        .target
        .extern_symbol("__elephc_eval_opcache_apply_restart");
    abi::emit_call_label(ctx.emitter, &symbol);
}

/// Returns whether the module declares any extern of the managed Intl bridge (`elephc_intl`).
///
/// A `--web` worker links `elephc_intl_request_reset` exactly when this holds: the symbol lives in
/// the same staticlib as the `elephc_intl_*` externs the Intl prelude declares, so an Intl-free
/// program never references it.
pub(super) fn module_links_intl_bridge(module: &Module) -> bool {
    module
        .extern_decls
        .iter()
        .any(|decl| decl.link_libs.iter().any(|lib| lib == "elephc_intl"))
}

/// Emits the `--web` top-level handler epilogue and returns to the bridge.
///
/// Like `emit_main_epilogue` it runs the per-request main local cleanup (so
/// owned refcounted top-level locals are released each request) and restores the
/// frame, but it `ret`s instead of exiting. Requested gc-stats are emitted after
/// cleanup for every request; process-end heap-debug diagnostics remain skipped.
pub(super) fn emit_web_handler_epilogue(ctx: &mut FunctionContext<'_>) {
    ctx.emitter.blank();
    ctx.emitter.comment("web handler epilogue + ret");
    // Each request is a PHP request: php-src calls the functions it registered with
    // register_shutdown_function() before its destructors, and `__rt_web_reset` rearms the queue.
    // An application lifecycle ends its bootstrap here instead and runs them at worker shutdown.
    if !ctx.module.web_application {
        // An exit() inside a shutdown function lands at the exit landing, which sees the phase
        // word and resumes right after this call: the remaining callbacks are skipped (as in
        // php) while the destructors, the output flush and the worker's next request go on.
        abi::emit_store_imm_to_symbol(ctx.emitter, "_web_shutdown_phase", 0, WEB_PHASE_SHUTDOWN);
        abi::emit_shutdown_functions_call(ctx.emitter, false);
        abi::emit_store_zero_to_symbol(ctx.emitter, "_web_shutdown_phase", 0);
        // Every return point emits this epilogue and the cleanup below is the same in each
        // copy, so only the first one defines the label the exit landing resumes at.
        if !ctx.web_shutdown_resume_defined {
            ctx.web_shutdown_resume_defined = true;
            ctx.emitter.label(WEB_SHUTDOWN_RESUME_LABEL);
        }
        // A destructor run by the local cleanup can `exit()` too: the landing resumes right after
        // that cleanup, so the output flush and the request-end steps below still happen.
        abi::emit_store_imm_to_symbol(ctx.emitter, "_web_shutdown_phase", 0, WEB_PHASE_CLEANUP);
    }
    emit_main_local_epilogue_cleanup(ctx);
    if !ctx.module.web_application {
        // Function static locals and ordinary globals die with the request, after the locals as
        // in php: their destructors run here, inside the request, not at the next one's reset.
        abi::emit_call_label(ctx.emitter, "__rt_web_release_roots");
        // So do the tick functions, after the globals as in the CLI epilogue: what only their
        // arguments or receivers keep alive is destructed into this request's response.
        abi::emit_call_label(ctx.emitter, "__rt_tick_release");
        if !ctx.web_cleanup_resume_defined {
            ctx.web_cleanup_resume_defined = true;
            ctx.emitter.label(WEB_CLEANUP_RESUME_LABEL);
        }
        abi::emit_store_zero_to_symbol(ctx.emitter, "_web_shutdown_phase", 0);
    }
    emit_eval_context_epilogue_cleanup(ctx);
    // Runtime-arbitrated constant slots run their destructors before the request's final output
    // flush, as php-src calls zend_call_destructors before php_output_end_all: a destructor that
    // starts a buffer and writes to it has its output drained by the flush below instead of being
    // discarded by the next request's reset, and a destructor writing into a buffer the script
    // left open folds into it before the drain, as in php. The slots stay registered and their
    // objects alive through the flush and the releases below (the release pass runs later), so
    // every destructor in between still sees the constants defined and readable.
    if !ctx.module.web_application && !ctx.module.conditional_constant_names.is_empty() {
        abi::emit_call_label(ctx.emitter, CONSTANT_SLOTS_DTOR_LABEL);
    }
    // php flushes the buffers still open at request shutdown, after the destructors, so
    // `ob_start(); echo "x";` and an `exit()` inside a buffer both send what they buffered.
    abi::emit_call_label(ctx.emitter, "__rt_ob_flush_all");
    // The drain's re-entry guard stays set after it finishes (a process exit never needs it
    // back). A handler that returns to a longer-lived loop must clear it, or the application
    // lifecycle's first request, whose own end-of-request drain follows, would drain nothing.
    abi::emit_store_zero_to_symbol(ctx.emitter, "_ob_flushing", 0);
    // Per-request local teardown may run PHP destructors, so it belongs inside
    // the request's `{main}` frame just like process-exit teardown does.
    if ctx.module.extern_decls.iter().any(|d| d.name == "elephc_pg_ini_boot") {
        ctx.emitter.bl_c("elephc_pg_request_end");
    }
    // The request's CPU timer stops with the request: the worker's idle time and the server's
    // own threads must not count against the next request's limit.
    if !ctx.module.web_application {
        abi::emit_call_label(ctx.emitter, "__rt_time_limit_release");
        // RSHUTDOWN drops the assertion callback and the request's directive changes. The
        // startup callback binding this request's `{main}` made goes too: the next request
        // binds it again in a reset heap arena.
        abi::emit_call_label(ctx.emitter, "__rt_assert_reset");
        abi::emit_call_label(ctx.emitter, "__rt_highlight_release");
        abi::emit_call_label(ctx.emitter, "__rt_assert_callback_release_startup");
    }
    // The Intl bridge keeps a default locale and a last-error text per worker thread; clear
    // them so `Locale::setDefault()` or an Intl error of this request cannot reach the next.
    if module_links_intl_bridge(ctx.module) {
        ctx.emitter.bl_c("elephc_intl_request_reset");
    }
    // The release pass for the runtime-arbitrated constant slots runs after every cleanup above
    // (roots, tick, eval context, the output flush and the assert releases), so all of those
    // destructors still saw the constants defined and readable, as php-src keeps the constant
    // table registered until after the request's destructors. The destructor pass ran before the
    // output flush above and keeps each object alive, so this release frees without re-running
    // anything; the roots cleanup skipped these slots, so the release routine is their only
    // releaser, and the repeated roots sweep collects globals written by the destructors the
    // passes ran. A second output drain then delivers what the late destructors buffered
    // (payload elements the destructor pass does not reach, objects the sweep releases), matching
    // php-src's guarantee that shutdown destructor output reaches the client; the drain's
    // re-entry guard is cleared again so the next request's own flush is not skipped. Sitting
    // before the instrumentation exit and the per-request heap-debug report, the release is
    // visible to both; the exit() landing resumes above and flows through here too.
    if !ctx.module.web_application && !ctx.module.conditional_constant_names.is_empty() {
        abi::emit_call_label(ctx.emitter, CONSTANT_SLOTS_RELEASE_LABEL);
        abi::emit_call_label(ctx.emitter, "__rt_web_release_roots");
        abi::emit_call_label(ctx.emitter, "__rt_ob_flush_all");
        abi::emit_store_zero_to_symbol(ctx.emitter, "_ob_flushing", 0);
    }
    emit_instr_exit(ctx);
    // Under `--web` the handler returns to the bridge server loop instead of
    // exiting, so the exit-based main epilogue (where `--gc-stats` normally
    // prints) is never reached. Emitting the counters here, once per request,
    // is the only way to observe them in server mode.
    //
    // The SAMPLED profile is deliberately NOT dumped here. Dumping is terminal —
    // it disarms the timer and marks the process stopped — so doing it per
    // request meant the first request ended sampling for the life of the worker,
    // and a later `monitor host:port` read a ring that had stopped filling. A
    // service is read through its endpoint, on demand, for as long as it runs;
    // per-request EXACT slices come from the instrumentation path, which brackets
    // each request and is not terminal.
    if ctx.gc_stats {
        emit_gc_stats(ctx);
    }
    if ctx.shared.counters {
        emit_counters_dump(ctx);
    }
    // A worker never reaches the exit path that prints the heap-debug report, so it prints here,
    // once per request, after the request's locals are released: the counters are the worker's
    // running totals, so a leak shows as live blocks that grow from one request to the next.
    if ctx.heap_debug {
        ctx.emitter
            .comment("heap-debug: print allocator summary and leak report to stderr");
        abi::emit_call_label(ctx.emitter, "__rt_heap_debug_report");
    }
    // The EXACT profile is not dumped here either. The bridge brackets every
    // request — `elephc_instr_request(1|2)` before the handler, `(0)` after — and
    // that close is what ends a slice and writes it, once, and only if one was
    // opened. Dumping from the epilogue as well wrote a profile for every request
    // including the ones that never started a slice, which is how an unprofiled
    // service filled its log.
    emit_web_exit_pop(ctx);
    emit_exception_activation_pop(ctx);
    emit_callee_saved_restores(ctx);
    abi::emit_frame_restore(ctx.emitter, ctx.frame_size);
    abi::emit_return(ctx.emitter);
    ctx.epilogue_emitted = true;
}

/// Emits the `--web` process-entry stub that drives the bridge server entry.
///
/// The stub is the real process entry (`_main`/`main`). It stores the OS argc/argv
/// to globals once, loads them plus the handler address into the first three
/// C-ABI integer argument registers, calls `elephc_web_run(argc, argv, &handler)`,
/// and exits the process with the bridge's integer return value. The handler
/// address (arg 2) is materialized last so a destination-register page load on
/// AArch64 cannot clobber the already-loaded argc/argv argument registers.
pub(super) fn emit_web_entry_stub(
    ctx: &mut FunctionContext<'_>,
    isolation: super::WebIsolation,
) -> crate::codegen::Result<()> {
    let target = ctx.emitter.target;
    if target.arch == Arch::AArch64 {
        ctx.emitter.raw(".align 2");
    }
    ctx.emitter.blank();
    ctx.emitter.comment(&format!(
        "--web process entry: call {}(argc, argv, &handler)",
        isolation.bridge_symbol()
    ));
    ctx.emitter.entry_label();
    abi::emit_frame_prologue(ctx.emitter, ctx.frame_size);
    ctx.emitter
        .comment("save argc/argv to globals for the bridge and handler");
    abi::emit_store_process_args_to_globals(ctx.emitter);
    // `--web` forks its workers from this process and each worker serves requests on its own
    // main stack, so the floor measured here stays valid in every child. Measuring before the
    // bridge call also keeps the clobbered argument registers away from `elephc_web_run`.
    stack_guard::emit_stack_limit_init_call(ctx.emitter);
    // Install the probe here — in the MASTER, before elephc_web_run forks — so the SIGPROF
    // sampler and the shared-memory ring are inherited by every worker. Placed in the handler
    // prologue instead, it would re-init per request in each worker and never share.
    emit_probe_init(ctx);
    // The instrument name table is set once in the master before the fork, so
    // workers inherit it; each worker's thread-local counters stay its own.
    emit_instr_init(ctx);
    // Enable the small-bin double-free guard for every --web worker process: a detected
    // double free `_exit(1)`s the worker (the prefork master respawns it), containing
    // corruption to one request. Cheap — a short bin-chain scan on free, with no
    // per-allocation free-list validation. Set once here at worker startup, not per
    // request. (A `--no-web-heap-guard` opt-out for benchmarking is a follow-up.)
    ctx.emitter.comment("enable web heap-guard flag");
    abi::emit_enable_web_heap_guard_flag(ctx.emitter);
    crate::codegen_support::fd_tables::emit_mark_standard_streams_once_call(ctx.emitter);
    // Once in the master, like php_module_startup(): every forked worker inherits it.
    crate::codegen_support::runtime::emit_startup_locale_call(ctx.emitter);
    // `--heap-debug` turns on its validation the same way: once, here in the master, so every
    // forked worker inherits it. `emit_main_prologue` does this for a CLI program, but a `--web`
    // build never runs that prologue, so the flag stayed 0 and `--heap-debug` did nothing.
    if ctx.heap_debug {
        ctx.emitter.comment("enable heap debug flag");
        abi::emit_enable_heap_debug_flag(ctx.emitter);
    }
    // BEFORE the preload, not after. The preload's own code can call `opcache_*`, and every
    // one of those answers comes from the bridge. Running it first left the bridge at its
    // DEFAULT configuration — a disabled cache — so `opcache_compile_file()` in a preload
    // answered `false` while the same call in every request answered `true`: one binary, one
    // file, opposite answers. That is the order-dependence the prologue install was added to
    // remove, reintroduced by the hoist in the one place that now runs ahead of it.
    //
    // The handler prologue still installs it per request, and that is not redundant: a worker
    // forked from this master inherits the installed configuration, but the handler call is
    // what a RECYCLED worker relies on. The call is a setter over compile-time constants, so
    // installing twice costs two stores.
    emit_opcache_configuration(ctx);
    emit_web_preload_startup(ctx)?;
    let argc_reg = abi::int_arg_reg_name(target, 0);
    let argv_reg = abi::int_arg_reg_name(target, 1);
    let handler_reg = abi::int_arg_reg_name(target, 2);
    abi::emit_load_symbol_to_reg(ctx.emitter, argc_reg, "_global_argc", 0);
    abi::emit_load_symbol_to_reg(ctx.emitter, argv_reg, "_global_argv", 0);
    // The bridge calls these bodies from Rust. On x86_64 it goes through an entry that keeps
    // the registers Rust expects preserved (`Emitter::sysv_callee_saved_entry`).
    let mut rust_entries = Vec::new();
    let mut rust_called = |symbol: String| {
        if target.arch != Arch::X86_64 {
            return symbol;
        }
        let entry = format!("{}_rust_entry", symbol);
        rust_entries.push((entry.clone(), symbol));
        entry
    };
    let bridge_symbol = if ctx.module.web_application {
        use crate::codegen::data_section::DataWord;
        let callbacks = ctx.data.add_words(vec![
            DataWord::Symbol(rust_called(WEB_HANDLER_SYMBOL.to_string())),
            DataWord::Symbol(rust_called(crate::names::function_symbol(crate::web_prelude::application::READY))),
            DataWord::Symbol(rust_called(crate::names::function_symbol(crate::web_prelude::application::REQUEST))),
            DataWord::Symbol(rust_called(crate::names::function_symbol(crate::web_prelude::application::SHUTDOWN))),
        ]);
        abi::emit_symbol_address(ctx.emitter, handler_reg, &callbacks);
        "elephc_web_run_application"
    } else {
        abi::emit_symbol_address(ctx.emitter, handler_reg, &rust_called(WEB_HANDLER_SYMBOL.to_string()));
        isolation.bridge_symbol()
    };
    // The selected entry is a `#[no_mangle] extern "C"` Rust symbol in the bridge
    // staticlib, so it carries the platform's C-ABI underscore: resolve it through
    // `extern_symbol` (`_elephc_web_run` on macOS, `elephc_web_run` on Linux).
    let bridge_entry = target.extern_symbol(bridge_symbol);
    abi::emit_call_label(ctx.emitter, &bridge_entry);
    abi::emit_exit_with_result_reg(ctx.emitter);
    for (entry, body) in rust_entries {
        ctx.emitter.sysv_callee_saved_entry(&entry, &body);
    }
    if ctx.module.web_application {
        crate::codegen::lower_inst::builtins::io::emit_application_stream_closer(ctx);
    }
    Ok(())
}

/// Gives nullable scalar frame locals a null tag before any conditional store can be skipped.
fn initialize_nullable_scalar_locals(ctx: &mut FunctionContext<'_>) {
    let slots: Vec<_> = ctx.function.locals.iter().filter(|local|
        local.kind == crate::ir::LocalKind::PhpLocal && local.ir_type == crate::ir::IrType::TaggedScalar
            && !local_slot_is_parameter(ctx.function, local.id))
        .map(|local| local.id).collect();
    for slot in slots {
        let offset = ctx.local_offset(slot).expect("declared nullable frame slot");
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        abi::emit_load_int_immediate(ctx.emitter, scratch,
            crate::codegen_support::sentinels::NULL_SENTINEL);
        abi::store_at_offset(ctx.emitter, scratch, offset);
        abi::emit_load_int_immediate(ctx.emitter, scratch,
            crate::codegen_support::sentinels::TAGGED_SCALAR_TAG_NULL);
        abi::store_at_offset(ctx.emitter, scratch, offset - 8);
    }
}

/// Zero-initializes cleanup-tracked locals so skipped assignments stay safe at epilogue.
fn zero_initialize_main_cleanup_locals(ctx: &mut FunctionContext<'_>) {
    for (_, _, ty, offset) in main_cleanup_locals(ctx) {
        match ty {
            PhpType::Str => {
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset - 8);
            }
            _ => {
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            }
        }
    }
}

/// Releases owned main locals that still hold refcounted storage at process exit.
fn emit_main_local_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    emit_hash_entry_ref_epilogue_cleanup(ctx);
    emit_ref_cell_owner_epilogue_cleanup(ctx);
    for (name, slot, ty, offset) in main_cleanup_locals(ctx) {
        ctx.emitter.comment(&format!("epilogue cleanup ${}", name));
        emit_owned_local_cleanup(ctx, slot, offset, &ty);
    }
    emit_eval_scope_epilogue_cleanup(ctx);
}

/// Returns main local slots that receive owned refcounted values through `StoreLocal`.
fn main_cleanup_locals(ctx: &FunctionContext<'_>) -> Vec<(String, LocalSlotId, PhpType, usize)> {
    let param_names = ctx
        .function
        .params
        .iter()
        .map(|param| param.name.as_str())
        .collect::<std::collections::HashSet<_>>();
    let mut locals = ctx
        .function
        .locals
        .iter()
        .filter(|local| local_kind_needs_epilogue_cleanup(local.kind))
        // Slots this frame only borrows, or whose ownership already moved into a return value,
        // must never be released here. Releasing a borrowed parameter is a use-after-free; it
        // is what made a read-only `array` param in a loop die under heap debug.
        .filter(|local| !ctx.function.no_epilogue_cleanup_slots.contains(&local.id))
        .filter(|local| {
            !ctx.local_slot_ever_stores_ref_cell_pointer(local.id)
                || ctx.has_dynamic_ref_cell_state(local.id)
        })
        .filter(|local| {
            local
                .name
                .as_deref()
                .is_none_or(|name| !param_names.contains(name))
        })
        .filter(|local| {
            ctx.local_slot_has_store(local.id) || function_has_eval_scope(ctx.function)
                || matches!(local.name.as_deref(), Some("argc" | "argv"))
        })
        .filter_map(|local| {
            let ty = local.php_type.codegen_repr();
            if !(matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted()) {
                return None;
            }
            let offset = ctx.local_offset(local.id).ok()?;
            let name = local
                .name
                .clone()
                .unwrap_or_else(|| format!("slot{}", local.id.as_raw()));
            Some((name, local.id, ty, offset))
        })
        .collect::<Vec<_>>();
    locals.sort_by_key(|(_, _, _, offset)| *offset);
    locals
}

/// Zero-initializes hidden ref-cell owner slots before any fallback promotion can run.
fn zero_initialize_ref_cell_owner_locals(ctx: &mut FunctionContext<'_>) {
    for (_, _, _, offset) in ref_cell_owner_locals(ctx) {
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    }
}

/// Initializes runtime flags for slots whose raw/ref-cell representation can change.
fn initialize_ref_cell_state_slots(ctx: &mut FunctionContext<'_>) {
    let mut slots = ctx
        .function
        .locals
        .iter()
        .filter_map(|local| {
            ctx.ref_cell_state_offset(local.id)
                .map(|offset| (local.id, offset))
        })
        .collect::<Vec<_>>();
    slots.sort_by_key(|(_, offset)| *offset);
    slots.dedup_by_key(|(_, offset)| *offset);
    for (slot, offset) in slots {
        let incoming_ref = ctx
            .function
            .params
            .get(slot.as_raw() as usize)
            .is_some_and(|param| param.by_ref);
        if incoming_ref {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 1);
            abi::store_at_offset(ctx.emitter, abi::int_result_reg(ctx.emitter), offset);
        } else {
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        }
    }
}

/// Releases hidden ref-cell owner slots that still hold fallback cells at exit.
fn emit_ref_cell_owner_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    let owners = ref_cell_owner_locals(ctx);
    emit_ref_cell_owner_epilogue_cleanup_for(ctx, owners, None, None);
}

/// Releases live foreach-by-reference aliases recorded in local representation words.
fn emit_hash_entry_ref_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    let mut slots = ctx
        .function
        .locals
        .iter()
        .filter(|local| ctx.local_slot_ever_stores_ref_cell_pointer(local.id))
        .map(|local| local.id)
        .collect::<Vec<_>>();
    slots.sort_by_key(|slot| slot.as_raw());
    slots.dedup();
    for slot in slots {
        ctx.release_counted_ref_binding(slot);
    }
}

/// Releases a precomputed set of hidden ref-cell owner slots.
fn emit_ref_cell_owner_epilogue_cleanup_for(
    ctx: &mut FunctionContext<'_>,
    owners: Vec<(String, LocalSlotId, PhpType, usize)>,
    transferred_owner: Option<LocalSlotId>,
    runtime_return_slot: Option<usize>,
) {
    for (name, slot, ty, offset) in owners {
        if !ctx.unwinding_cleanup && Some(slot) == transferred_owner
            && ctx.function.locals[slot.as_raw() as usize].kind == LocalKind::ReturnRefCell
        {
            continue;
        }
        let done = if ctx.function.locals[slot.as_raw() as usize].kind == LocalKind::ReturnRefCell {
            return_epilogues::emit_transfer_guard(ctx, slot, runtime_return_slot)
        } else { None };
        ctx.emitter
            .comment(&format!("epilogue cleanup ref-cell owner ${}", name));
        emit_ref_cell_owner_cleanup(ctx, offset, &ty);
        if let Some(done) = done { ctx.emitter.label(&done); }
    }
}

/// Detaches a non-null ref-cell owner before releasing its cell, including throwing payloads.
fn emit_ref_cell_owner_cleanup(ctx: &mut FunctionContext<'_>, offset: usize, ty: &PhpType) {
    let done = ctx.next_label("ref_cell_owner_cleanup_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::load_at_offset_scratch(ctx.emitter, "x9", offset, "x11");
            ctx.emitter.instruction(&format!("cbz x9, {}", done));              // skip released or never-created fallback ref-cells
            abi::emit_reg_move(ctx.emitter, "x0", "x9");
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            emit_ref_cell_cleanup_call(ctx, "x0", ty);
        }
        Arch::X86_64 => {
            abi::load_at_offset_scratch(ctx.emitter, "r11", offset, "r10");
            ctx.emitter.instruction("test r11, r11");                           // check whether this owner still holds a fallback ref-cell
            ctx.emitter.instruction(&format!("je {}", done));                   // skip released or never-created fallback ref-cells
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            emit_ref_cell_cleanup_call(ctx, "r11", ty);
        }
    }
    ctx.emitter.label(&done);
}

/// Selects propagating or exception-preserving retirement for the owned reference cell.
fn emit_ref_cell_cleanup_call(ctx: &mut FunctionContext<'_>, cell_reg: &str, ty: &PhpType) {
    if ctx.unwinding_cleanup {
        abi::emit_release_local_ref_cell_preserving_exception(ctx.emitter, cell_reg, ty);
    } else {
        abi::emit_release_local_ref_cell(ctx.emitter, cell_reg, ty);
    }
}

/// Returns hidden owner locals that track promoted fallback ref-cells.
fn ref_cell_owner_locals(ctx: &FunctionContext<'_>) -> Vec<(String, LocalSlotId, PhpType, usize)> {
    let mut locals = ctx
        .function
        .locals
        .iter()
        .filter(|local| matches!(local.kind, LocalKind::RefCell | LocalKind::ReturnRefCell))
        .filter_map(|local| {
            let offset = ctx.local_offset(local.id).ok()?;
            let name = local
                .name
                .clone()
                .unwrap_or_else(|| format!("slot{}", local.id.as_raw()));
            Some((name, local.id, local.php_type.codegen_repr(), offset))
        })
        .collect::<Vec<_>>();
    locals.sort_by_key(|(_, _, _, offset)| *offset);
    locals
}

/// Zero-initializes persistent eval scope handles before the first eval call can allocate one.
fn zero_initialize_eval_scope_locals(ctx: &mut FunctionContext<'_>) {
    for (_, offset) in eval_scope_locals(ctx) {
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    }
}

/// Zero-initializes persistent eval context handles before the first eval call can allocate one.
fn zero_initialize_eval_context_locals(ctx: &mut FunctionContext<'_>) {
    for (_, offset) in eval_context_locals(ctx) {
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    }
}

/// Releases persistent eval scopes allocated for this frame.
fn emit_eval_scope_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    for (name, offset) in eval_scope_locals(ctx) {
        ctx.emitter.comment(&format!("epilogue cleanup {}", name));
        emit_eval_scope_cleanup(ctx, offset);
    }
}

/// Releases persistent eval contexts allocated for this frame.
fn emit_eval_context_epilogue_cleanup(ctx: &mut FunctionContext<'_>) {
    for (name, offset) in eval_context_locals(ctx) {
        ctx.emitter.comment(&format!("epilogue cleanup {}", name));
        emit_eval_context_cleanup(ctx, offset);
    }
}

/// Frees one persistent eval scope handle when it was allocated.
fn emit_eval_scope_cleanup(ctx: &mut FunctionContext<'_>, offset: usize) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("eval_scope_cleanup_done");
    abi::load_at_offset(ctx.emitter, result_reg, offset);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_scope_free");
    // The Rust scope is gone before a contained destructor exception can reenter frame cleanup.
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    emit_eval_handle_cleanup_call(ctx, &symbol, result_reg);
    ctx.emitter.label(&done);
}

/// Frees one persistent eval context handle when it was allocated.
fn emit_eval_context_cleanup(ctx: &mut FunctionContext<'_>, offset: usize) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("eval_context_cleanup_done");
    abi::load_at_offset(ctx.emitter, result_reg, offset);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    let symbol = ctx.emitter.target.extern_symbol("__elephc_eval_context_free");
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    emit_eval_handle_cleanup_call(ctx, &symbol, result_reg);
    ctx.emitter.label(&done);
}

/// Releases a detached eval handle without allowing exceptional frame cleanup to escape early.
fn emit_eval_handle_cleanup_call(ctx: &mut FunctionContext<'_>, symbol: &str, handle_reg: &str) {
    if ctx.unwinding_cleanup {
        abi::emit_unary_cleanup_preserving_exception(ctx.emitter, symbol, handle_reg);
    } else {
        abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(ctx.emitter.target, 0), handle_reg);
        abi::emit_call_label(ctx.emitter, symbol);
    }
}

/// Returns hidden eval scope slots and their frame offsets.
fn eval_scope_locals(ctx: &FunctionContext<'_>) -> Vec<(String, usize)> {
    let mut locals = ctx
        .function
        .locals
        .iter()
        .filter(|local| matches!(local.kind, LocalKind::EvalScope | LocalKind::EvalGlobalScope))
        .filter_map(|local| {
            let offset = ctx.local_offset(local.id).ok()?;
            let name = local
                .name
                .clone()
                .unwrap_or_else(|| format!("slot{}", local.id.as_raw()));
            Some((name, offset))
        })
        .collect::<Vec<_>>();
    locals.sort_by_key(|(_, offset)| *offset);
    locals
}

/// Returns hidden eval context slots and their frame offsets.
fn eval_context_locals(ctx: &FunctionContext<'_>) -> Vec<(String, usize)> {
    let mut locals = ctx
        .function
        .locals
        .iter()
        .filter(|local| local.kind == LocalKind::EvalContext)
        .filter_map(|local| {
            let offset = ctx.local_offset(local.id).ok()?;
            let name = local
                .name
                .clone()
                .unwrap_or_else(|| format!("slot{}", local.id.as_raw()));
            Some((name, offset))
        })
        .collect::<Vec<_>>();
    locals.sort_by_key(|(_, offset)| *offset);
    locals
}

/// Returns true when the function owns a persistent eval scope local.
fn function_has_eval_scope(function: &Function) -> bool {
    function
        .locals
        .iter()
        .any(|local| matches!(local.kind, LocalKind::EvalScope | LocalKind::EvalGlobalScope))
}

/// Releases a string local through the validating heap-free helper.
///
/// `__rt_heap_free_safe` skips non-heap pointers (null for uninitialized locals,
/// .rodata, out-of-range) and frees plausible live heap blocks, so it safely handles
/// the zero-length owned strings that `__rt_str_persist` now allocates. The previous
/// `cbz len` guard skipped them and leaked every owned empty string at scope exit.
pub(super) fn emit_main_string_cleanup(ctx: &mut FunctionContext<'_>, offset: usize) {
    let (ptr_reg, _) = abi::string_result_regs(ctx.emitter);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::load_at_offset(ctx.emitter, ptr_reg, offset);
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("mov {}, {}", result_reg, ptr_reg));      // pass the local string pointer to the validating heap-free helper
            abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        }
        Arch::X86_64 => {
            if ptr_reg != result_reg {
                ctx.emitter
                    .instruction(&format!("mov {}, {}", result_reg, ptr_reg));  // pass the local string pointer to the validating heap-free helper
            }
            abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe");
        }
    }
}

/// Clears and releases a non-null refcounted local so destructor throws cannot release it twice.
pub(super) fn emit_main_refcounted_cleanup(ctx: &mut FunctionContext<'_>, offset: usize, ty: &PhpType) {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let done = ctx.next_label("main_refcounted_cleanup_done");
    abi::load_at_offset(ctx.emitter, result_reg, offset);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cbz {}, {}", result_reg, done));         // skip uninitialized refcounted locals
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("test {}, {}", result_reg, result_reg));  // check whether the refcounted local is initialized
            ctx.emitter.instruction(&format!("je {}", done));                   // skip uninitialized refcounted locals
        }
    }
    abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
    if ctx.unwinding_cleanup {
        abi::emit_decref_preserving_exception(ctx.emitter, ty);
    } else {
        abi::emit_decref_if_refcounted(ctx.emitter, ty);
    }
    ctx.emitter.label(&done);
}

/// Zero-initializes function locals that may be released by the shared epilogue.
fn zero_initialize_function_cleanup_locals(ctx: &mut FunctionContext<'_>) {
    for (_, slot, ty, offset) in function_cleanup_locals(ctx, None) {
        if local_slot_is_parameter(ctx.function, slot) {
            continue;
        }
        match ty {
            PhpType::Str => {
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset - 8);
            }
            _ => {
                abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            }
        }
    }
}

/// Releases owned function locals that do not transfer ownership to this return path.
fn emit_function_local_epilogue_cleanup(
    ctx: &mut FunctionContext<'_>,
    skip_return_slot: Option<LocalSlotId>,
    runtime_return_slot: Option<usize>,
) {
    if ctx.exception_activation_offset.is_some() && is_destructor(ctx.function) {
        // An explicit `$o->__destruct()` call reads this result, so the cleanup walker's
        // status register must not replace it, nor release the local it was moved out of.
        let return_ty = if ctx.function.flags.by_ref_return {
            PhpType::Pointer(None)
        } else {
            ctx.function.return_php_type.codegen_repr()
        };
        let preserves_return = !matches!(return_ty, PhpType::Void | PhpType::Never);
        if preserves_return {
            push_return_value(ctx, &return_ty);
        }
        destructor_cleanup::emit_detach_returned_local(ctx, skip_return_slot, runtime_return_slot);
        destructor_cleanup::emit_call(ctx, preserves_return.then_some(&return_ty));
        if preserves_return {
            pop_return_value(ctx, &return_ty);
        }
        return;
    }
    // Instrument exit runs FIRST — before the early return for cleanup-free
    // functions — so every return path records the exit. It preserves the
    // return value across its own call.
    emit_instr_exit(ctx);
    let cleanup_locals = function_cleanup_locals(ctx, skip_return_slot);
    let ref_cell_owners = ref_cell_owner_locals(ctx);
    let has_hash_entry_refs = ctx
        .function
        .locals
        .iter()
        .any(|local| ctx.local_slot_ever_stores_ref_cell_pointer(local.id));
    let eval_scopes = eval_scope_locals(ctx);
    let eval_contexts = eval_context_locals(ctx);
    if cleanup_locals.is_empty()
        && ref_cell_owners.is_empty()
        && !has_hash_entry_refs
        && eval_scopes.is_empty()
        && eval_contexts.is_empty()
    {
        return;
    }
    let return_ty = if ctx.function.flags.by_ref_return {
        PhpType::Pointer(None)
    } else {
        ctx.function.return_php_type.codegen_repr()
    };
    let preserves_return = !matches!(return_ty, PhpType::Void | PhpType::Never);
    if preserves_return {
        push_return_value(ctx, &return_ty);
    }
    emit_hash_entry_ref_epilogue_cleanup(ctx);
    emit_ref_cell_owner_epilogue_cleanup_for(ctx, ref_cell_owners, skip_return_slot, runtime_return_slot);
    for (name, slot, ty, offset) in cleanup_locals {
        let done = return_epilogues::emit_transfer_guard(ctx, slot, runtime_return_slot);
        ctx.emitter.comment(&format!("epilogue cleanup ${}", name));
        emit_owned_local_cleanup(ctx, slot, offset, &ty);
        if let Some(done) = done { ctx.emitter.label(&done); }
    }
    for (name, offset) in eval_scopes {
        ctx.emitter.comment(&format!("epilogue cleanup {}", name));
        emit_eval_scope_cleanup(ctx, offset);
    }
    for (name, offset) in eval_contexts {
        ctx.emitter.comment(&format!("epilogue cleanup {}", name));
        emit_eval_context_cleanup(ctx, offset);
    }
    if preserves_return {
        pop_return_value(ctx, &return_ty);
    }
}

/// Returns function local slots that receive owned refcounted values through `StoreLocal`.
///
/// `skip_return_slot` excludes the one local whose refcounted owner is transferred by the
/// current return terminator. It is deliberately path-local: another `return` in the same
/// function may return a scalar or a different value and must still release this slot.
pub(super) fn function_cleanup_locals(
    ctx: &FunctionContext<'_>,
    skip_return_slot: Option<LocalSlotId>,
) -> Vec<(String, LocalSlotId, PhpType, usize)> {
    let mut locals = ctx
        .function
        .locals
        .iter()
        .filter(|local| local_kind_needs_epilogue_cleanup(local.kind))
        // Slots this frame only borrows, or whose ownership already moved into a return value,
        // must never be released here. Inlining rejects unwindable callees whose return slot
        // still owns a value before `Return`, because this global exclusion cannot express
        // that path-sensitive ownership transition.
        .filter(|local| !ctx.function.no_epilogue_cleanup_slots.contains(&local.id))
        .filter(|local| {
            !ctx.local_slot_ever_stores_ref_cell_pointer(local.id)
                || ctx.has_dynamic_ref_cell_state(local.id)
        })
        .filter(|local| {
            !local_slot_is_parameter(ctx.function, local.id)
                || ctx.owns_parameter_slot(local.id)
        })
        .filter(|local| Some(local.id) != skip_return_slot)
        .filter(|local| {
            ctx.local_slot_has_store(local.id)
                || ctx.owns_parameter_slot(local.id)
                || function_has_eval_scope(ctx.function)
        })
        .filter_map(|local| {
            let ty = local.php_type.codegen_repr();
            if !cleanup_tracked_codegen_type(&ty) {
                return None;
            }
            let offset = ctx.local_offset(local.id).ok()?;
            let name = local
                .name
                .clone()
                .unwrap_or_else(|| format!("slot{}", local.id.as_raw()));
            Some((name, local.id, ty, offset))
        })
        .collect::<Vec<_>>();
    locals.sort_by_key(|(_, _, _, offset)| *offset);
    locals
}

/// Returns whether the frame epilogue owns the refcounted value in a local slot.
pub(super) fn local_slot_has_epilogue_owner(
    ctx: &FunctionContext<'_>,
    slot: LocalSlotId,
) -> bool {
    let cleanup_locals = if ctx.is_main {
        main_cleanup_locals(ctx)
    } else {
        function_cleanup_locals(ctx, None)
    };
    cleanup_locals
        .iter()
        .any(|(_, cleanup_slot, _, _)| *cleanup_slot == slot)
}

/// Returns whether a local slot belongs to a function parameter.
fn local_slot_is_parameter(function: &Function, slot: LocalSlotId) -> bool {
    function.params.get(slot.as_raw() as usize).is_some()
}

/// Releases one owned raw local unless its runtime slot currently holds a ref-cell pointer.
pub(super) fn emit_owned_local_cleanup(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    offset: usize,
    ty: &PhpType,
) {
    if ctx.numeric_local_slots.contains(&slot) {
        // -- numeric cells have no child that can run a PHP destructor --
        if ctx.numeric_frame_only_slots.contains(&slot) {
            // -- every store to this slot publishes storage owned by this frame --
            abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
            return;
        }
        let result = abi::int_result_reg(ctx.emitter);
        abi::load_at_offset(ctx.emitter, result, offset);
        let done = ctx.next_label("numeric_local_cleanup_done");
        abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
        abi::emit_store_zero_to_local_slot(ctx.emitter, offset);
        let cells = ctx.numeric_cell_offsets_sorted();
        if !cells.is_empty() && cells.len() <= 4 {
            // -- a checked numeric local may hold a transient frame cell instead of a heap box --
            let scratch = abi::secondary_scratch_reg(ctx.emitter);
            for cell_offset in cells {
                abi::emit_frame_slot_address(ctx.emitter, scratch, cell_offset);
                ctx.emitter.instruction(&format!(                               // compare the retiring pointer with this frame cell
                    "cmp {}, {}",
                    result, scratch
                ));
                abi::emit_branch_if_equal_wide(ctx.emitter, &done);                // frame cells own no heap payload
            }
        }
        abi::emit_decref_if_refcounted(ctx.emitter, &PhpType::Mixed);
        ctx.emitter.label(&done);
        return;
    }
    let done = ctx
        .ref_cell_state_offset(slot)
        .map(|_| ctx.next_label("raw_local_cleanup_done"));
    if let (Some(state_offset), Some(done)) = (ctx.ref_cell_state_offset(slot), done.as_ref()) {
        let state_reg = abi::int_result_reg(ctx.emitter);
        abi::load_at_offset(ctx.emitter, state_reg, state_offset);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(                                        // skip raw cleanup while this slot stores a ref-cell pointer
                    &format!("cbnz {}, {}", state_reg, done)
                );
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(                                        // test whether this slot currently stores a ref-cell pointer
                    &format!("test {}, {}", state_reg, state_reg)
                );
                ctx.emitter
                    .instruction(&format!("jne {}", done));                     // skip raw cleanup for the ref-cell representation
            }
        }
    }
    match ty {
        PhpType::Str => emit_main_string_cleanup(ctx, offset),
        PhpType::Callable => emit_main_refcounted_cleanup(ctx, offset, ty),
        other if other.is_refcounted() => emit_main_refcounted_cleanup(ctx, offset, other),
        _ => {}
    }
    if let Some(done) = done {
        ctx.emitter.label(&done);
    }
}

/// Returns whether a local kind can own values through ordinary `StoreLocal`.
fn local_kind_needs_epilogue_cleanup(kind: LocalKind) -> bool {
    matches!(
        kind,
        LocalKind::PhpLocal
            | LocalKind::HiddenTemp
            | LocalKind::OwnedTemp
            | LocalKind::NamedArgTemp
    )
}

/// Returns the local slot whose cleanup this return path must skip, if ownership is transferred.
pub(super) fn return_cleanup_skip_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Option<LocalSlotId> {
    let result_ty = ctx.function.value(value)?.php_type.codegen_repr();
    let return_ty = ctx.function.return_php_type.codegen_repr();
    let mut visited = HashSet::new();
    let slot = return_cleanup_skip_slot_inner(
        ctx.function,
        value,
        &result_ty,
        &return_ty,
        &mut visited,
    )?;
    function_cleanup_locals(ctx, None)
        .iter()
        .any(|(_, owned_slot, _, _)| *owned_slot == slot)
        .then_some(slot)
}

/// Returns whether a string return transfers an ordinary local owner out of the frame.
///
/// The slot trace alone also finds borrowed parameters, whose slots are never epilogue owners.
/// Requiring a non-parameter cleanup local with a real store matches the local epilogue's transfer
/// case and lets descriptor wrappers avoid persisting an already-owned result.
pub(in crate::codegen) fn return_transfers_local_string_owner(
    function: &Function,
    value: ValueId,
) -> bool {
    let Some(result_ty) = function.value(value).map(|value| value.php_type.codegen_repr()) else {
        return false;
    };
    let return_ty = function.return_php_type.codegen_repr();
    let Some(slot) = return_cleanup_skip_slot_inner(
        function, value, &result_ty, &return_ty, &mut HashSet::new(),
    ) else {
        return false;
    };
    if local_slot_is_parameter(function, slot)
        || function.no_epilogue_cleanup_slots.contains(&slot)
    {
        return false;
    }
    let Some(local) = function.locals.get(slot.as_raw() as usize) else {
        return false;
    };
    local.id == slot
        && local_kind_needs_epilogue_cleanup(local.kind)
        && local.php_type.codegen_repr() == PhpType::Str
        && function.instructions.iter().any(|instruction| {
            instruction.op == Op::StoreLocal
                && instruction.immediate == Some(Immediate::LocalSlot(slot))
        })
}

/// Recursively traces forwarding return values back to the owned local they transfer.
fn return_cleanup_skip_slot_inner(
    function: &Function,
    value: ValueId,
    result_ty: &PhpType,
    return_ty: &PhpType,
    visited: &mut HashSet<ValueId>,
) -> Option<LocalSlotId> {
    if !visited.insert(value) {
        return None;
    }
    let value_ref = function.value(value)?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return None;
    };
    let inst = function.instruction(inst)?;
    match inst.op {
        Op::LoadLocal => {
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else {
                return None;
            };
            let local_ty = local_codegen_type(function, slot)?;
            if local_load_transfers_stored_owner(&local_ty, result_ty)
                && return_preserves_result_owner(result_ty, return_ty)
            {
                Some(slot)
            } else {
                None
            }
        }
        Op::ArrayToMixed | Op::HashToMixed => {
            let source = *inst.operands.first()?;
            let slot = direct_return_local_slot_inner(function, source, visited)?;
            let local_ty = local_codegen_type(function, slot)?;
            if cleanup_tracked_codegen_type(&local_ty)
                && return_preserves_result_owner(result_ty, return_ty)
            {
                Some(slot)
            } else {
                None
            }
        }
        Op::Move | Op::Borrow => {
            let source = *inst.operands.first()?;
            return_cleanup_skip_slot_inner(function, source, result_ty, return_ty, visited)
        }
        _ => None,
    }
}

/// Recursively traces forwarding values to the local slot that backs them.
fn direct_return_local_slot_inner(
    function: &Function,
    value: crate::ir::ValueId,
    visited: &mut HashSet<ValueId>,
) -> Option<LocalSlotId> {
    if !visited.insert(value) {
        return None;
    }
    let value = function.value(value)?;
    let ValueDef::Instruction { inst, .. } = value.def else {
        return None;
    };
    let inst = function.instruction(inst)?;
    match inst.op {
        Op::LoadLocal => match inst.immediate {
            Some(Immediate::LocalSlot(slot)) => Some(slot),
            _ => None,
        },
        Op::ArrayToMixed | Op::HashToMixed => {
            let source = *inst.operands.first()?;
            direct_return_local_slot_inner(function, source, visited)
        }
        Op::Move | Op::Borrow => {
            let source = *inst.operands.first()?;
            direct_return_local_slot_inner(function, source, visited)
        }
        _ => None,
    }
}

/// Returns a local slot's codegen PHP type.
fn local_codegen_type(function: &Function, slot: LocalSlotId) -> Option<PhpType> {
    function
        .locals
        .get(slot.as_raw() as usize)
        .filter(|local| local.id == slot)
        .map(|local| local.php_type.codegen_repr())
}

/// Returns true when a codegen type carries refcounted ownership to release or transfer.
fn cleanup_tracked_codegen_type(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted()
}

/// Returns true when loading a local into an SSA result leaves the same owner in the result.
fn local_load_transfers_stored_owner(local_ty: &PhpType, result_ty: &PhpType) -> bool {
    if !cleanup_tracked_codegen_type(local_ty) {
        return false;
    }
    if local_ty == result_ty {
        return true;
    }
    matches!(
        (local_ty, result_ty),
        (PhpType::Array(_), PhpType::Array(_))
            | (PhpType::AssocArray { .. }, PhpType::AssocArray { .. })
            | (PhpType::Array(_), PhpType::AssocArray { .. })
            | (PhpType::AssocArray { .. }, PhpType::Array(_))
    )
}

/// Returns true when final return lowering preserves the loaded refcounted result owner.
fn return_preserves_result_owner(result_ty: &PhpType, return_ty: &PhpType) -> bool {
    if !cleanup_tracked_codegen_type(result_ty) || !cleanup_tracked_codegen_type(return_ty) {
        return false;
    }
    if result_ty == return_ty {
        return true;
    }
    matches!(
        (result_ty, return_ty),
        (PhpType::Array(_), PhpType::Array(_))
            | (PhpType::AssocArray { .. }, PhpType::AssocArray { .. })
            | (PhpType::Array(_), PhpType::AssocArray { .. })
            | (PhpType::AssocArray { .. }, PhpType::Array(_))
    )
}

/// Preserves the current typed return value on the temporary stack.
fn push_return_value(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_push_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_push_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
        PhpType::TaggedScalar => {
            abi::emit_push_reg_pair(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter),
            );
        }
        _ => {
            abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
    }
}

/// Restores a typed return value preserved by `push_return_value`.
pub(super) fn pop_return_value(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    match ty.codegen_repr() {
        PhpType::Float => {
            abi::emit_pop_float_reg(ctx.emitter, abi::float_result_reg(ctx.emitter));
        }
        PhpType::Str => {
            let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
            abi::emit_pop_reg_pair(ctx.emitter, ptr_reg, len_reg);
        }
        PhpType::TaggedScalar => {
            abi::emit_pop_reg_pair(
                ctx.emitter,
                abi::int_result_reg(ctx.emitter),
                crate::codegen::sentinels::tagged_scalar_tag_reg(ctx.emitter),
            );
        }
        _ => {
            abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        }
    }
}

/// Emits the `--probe` initialization call in main's prologue: hands the
/// embedded symbol table's address and entry count to `elephc_probe_init`,
/// which installs the SIGPROF handler and arms the profiling timer. Inert
/// unless the probe symbol table was built (i.e. `--probe`).
fn emit_probe_init(ctx: &mut FunctionContext<'_>) {
    let target = ctx.emitter.target;
    // The project's include/exclude rules reach the probe before anything can count, and
    // so does where it reads a request's peak memory (the start-up text is baked whenever
    // the probe is linked).
    if ctx.shared.apm_rules {
        crate::codegen_support::apm_init::emit_apm_rules_slot(ctx.emitter);
        crate::codegen_support::apm_init::emit_heap_peak_slot(ctx.emitter);
    }
    if let Some((table_label, count)) = ctx.shared.probe_table.clone() {
        ctx.emitter.comment("probe: install SIGPROF sampler (--probe)");
        // The instrumentation's half of an exact capture, for the endpoint:
        // slots, because a `--with-apm` build links the probe without it.
        // Published before `elephc_probe_init` starts the endpoint's thread:
        // an `--exact` ask answered in between was told the binary carries no
        // profiler (review).
        let scratch = abi::int_arg_reg_name(target, 0);
        for (index, capture) in [
            "elephc_instr_capture_arm",
            "elephc_instr_capture_take",
            "elephc_instr_capture_cancel",
            "elephc_instr_capture_blocked_by",
        ]
        .iter()
        .enumerate()
        {
            abi::emit_symbol_address(ctx.emitter, scratch, &target.extern_symbol(capture));
            abi::emit_store_reg_to_symbol(
                ctx.emitter,
                scratch,
                &target.extern_symbol("elephc_probe_instr_capture"),
                index * 8,
            );
        }
        let table_arg = abi::int_arg_reg_name(target, 0);
        let count_arg = abi::int_arg_reg_name(target, 1);
        let key_arg = abi::int_arg_reg_name(target, 2);
        abi::emit_symbol_address(ctx.emitter, table_arg, &table_label);
        abi::emit_load_int_immediate(ctx.emitter, count_arg, count as i64);
        let key_symbol = target.extern_symbol("elephc_probe_build_key");
        abi::emit_symbol_address(ctx.emitter, key_arg, &key_symbol);
        // `elephc_probe_init` is a `#[no_mangle] extern "C"` Rust symbol in the probe
        // staticlib; resolve its platform C-ABI mangling like the web bridge entry.
        let entry = target.extern_symbol("elephc_probe_init");
        abi::emit_call_label(ctx.emitter, &entry);
        // `--apm-collector` with the profiler: the counters go out too.
        if ctx.shared.apm_collector {
            emit_apm_init_call(ctx.emitter, true, false);
        }
    } else if ctx.shared.apm_only {
        emit_apm_init_call(ctx.emitter, ctx.shared.apm_collector, false);
    } else {
        return;
    }
    // A script that sends its counters counts its whole run, as `monitor`
    // counts a run it launched; the exit hook closes it with the exit status
    // (review). A `--web` service's run is its lifetime, not a transaction.
    if ctx.shared.apm_collector && !ctx.web {
        abi::emit_call_label(ctx.emitter, &target.extern_symbol("elephc_probe_run_begin"));
    }
    // Publish the route-tagging entry into the core runtime's `_elephc_probe_route_fn`
    // slot so the --web bridge can call it without a dlsym or a compile-time coupling.
    // This reference also keeps `elephc_probe_set_route` from being dead-stripped (it is
    // otherwise reached only through this slot). Both symbols exist only under --probe.
    let set_route = target.extern_symbol("elephc_probe_set_route");
    let scratch = abi::int_arg_reg_name(target, 0);
    abi::emit_symbol_address(ctx.emitter, scratch, &set_route);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_probe_route_fn"), 0);
    // Publish the worker re-arm entry the same way: the --web bridge calls it to
    // restore the profiling timer the post-fork disarm turned off.
    let rearm = target.extern_symbol("elephc_probe_rearm");
    abi::emit_symbol_address(ctx.emitter, scratch, &rearm);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_probe_rearm_fn"), 0);
    let verify = target.extern_symbol("elephc_probe_verify_query");
    abi::emit_symbol_address(ctx.emitter, scratch, &verify);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_verify_fn"),
        0,
    );
    // Publish the transaction-monitoring entries (`--apm`): the --web master
    // enables counting through the first, and every request records its status
    // and wall time through the second.
    let apm_enable = target.extern_symbol("elephc_probe_apm_enable");
    abi::emit_symbol_address(ctx.emitter, scratch, &apm_enable);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_apm_fn"),
        0,
    );
    let note_transaction = target.extern_symbol("elephc_probe_note_transaction");
    abi::emit_symbol_address(ctx.emitter, scratch, &note_transaction);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_txn_fn"),
        0,
    );
    let reap = target.extern_symbol("elephc_probe_reap");
    abi::emit_symbol_address(ctx.emitter, scratch, &reap);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_reap_fn"),
        0,
    );
    let settle = target.extern_symbol("elephc_probe_settle_request");
    abi::emit_symbol_address(ctx.emitter, scratch, &settle);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_settle_fn"),
        0,
    );
    let request_begin = target.extern_symbol("elephc_probe_request_begin");
    abi::emit_symbol_address(ctx.emitter, scratch, &request_begin);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_begin_fn"),
        0,
    );
    let request_end = target.extern_symbol("elephc_probe_request_end");
    abi::emit_symbol_address(ctx.emitter, scratch, &request_end);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_end_fn"),
        0,
    );
    let apm_event = target.extern_symbol("elephc_probe_apm_event");
    abi::emit_symbol_address(ctx.emitter, scratch, &apm_event);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_apm_event_fn"),
        0,
    );
    // And each web request's trace context, which the exact runtime's trace hook hands
    // on in a combined build, where it owns the bridge's slot (review).
    abi::emit_symbol_address(ctx.emitter, scratch, &target.extern_symbol("elephc_probe_trace_begin"));
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_probe_trace_fn"), 0);
    // Whether the bridges time their database and network calls is asked
    // through this slot. Installed in every probe build, the combined one
    // included, because under --apm the answer is yes from boot: a request's
    // queries are counted per route whether or not a profile is being taken.
    emit_event_active_slot(ctx.emitter);
    // A marker `monitor` can find by reading the file, before it runs anything.
    // Detection has to work from OUTSIDE the process — the whole point is to tell
    // a user "this binary cannot be monitored, rebuild it" instead of launching
    // it and reporting an empty profile, which reads as "your program is fast".
    // A named global rather than an anonymous string, so nothing strips it and
    // `strings` shows a human why it is there.
    // A `--with-apm` build carries no profiler, so it says what it is instead:
    // `monitor` must not promise a profile it cannot take.
    if ctx.shared.apm_only {
        ctx.data.add_named_symbol(
            target.extern_symbol("elephc_apm_marker"),
            b"elephc-apm-v1 (built with --with-apm)\0",
        );
    } else {
        ctx.data.add_named_symbol(
            target.extern_symbol("elephc_monitoring_marker"),
            b"elephc-monitoring-v1 (built with --with-monitoring)\0",
        );
    }
    // Hand the sampler the address of the allocation counter, so it can attribute
    // allocation deltas to the stack it samples — the same shape as Go's heap
    // profile. A pointer rather than the symbol, so `_gc_allocs` stays a name only
    // the emitted assembly resolves.
    abi::emit_symbol_address(ctx.emitter, scratch, "_gc_allocs");
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_probe_allocs_ptr"),
        0,
    );
    if !ctx.shared.instrument.is_on() {
        emit_probe_io_slots(ctx.emitter);
    }
}


/// Emits the `--probe` exit dump call at main's epilogue: disarms the timer and
/// writes the folded profile to stderr. Placed like the gc-stats dump.
fn emit_probe_dump(ctx: &mut FunctionContext<'_>) {
    if ctx.shared.probe_table.is_none() {
        return;
    }
    ctx.emitter.comment("probe: dump folded profile to stderr (--probe)");
    let entry = ctx.emitter.target.extern_symbol("elephc_probe_dump");
    abi::emit_call_label(ctx.emitter, &entry);
}

/// Emits the `--instrument` name table and the `elephc_instr_init` call in main's
/// prologue (and the `--web` entry stub). The table is `(name_ptr, name_len,
/// location_ptr, location_len)` quads in function-id order — the registry the per-function prologues built as
/// they were emitted. Main is emitted last, so the registry is complete here.
/// Inert unless `--instrument`.
fn emit_instr_init(ctx: &mut FunctionContext<'_>) {
    if !ctx.shared.instrument.is_on() {
        return;
    }
    let names = ctx.shared.instr_registry().to_vec();
    if names.is_empty() {
        return;
    }
    let locations = ctx.shared.instr_locations().to_vec();
    // Four words per function: its name, then where it is declared (`path:line`,
    // empty when unknown), each as a pointer and a length.
    let mut words = Vec::with_capacity(names.len() * 4);
    for (index, name) in names.iter().enumerate() {
        let (name_label, name_len) = ctx.data.add_string(name.as_bytes());
        words.push(DataWord::Symbol(name_label));
        words.push(DataWord::U64(name_len as u64));
        let location = locations.get(index).map(String::as_str).unwrap_or("");
        let (location_label, location_len) = ctx.data.add_string(location.as_bytes());
        words.push(DataWord::Symbol(location_label));
        words.push(DataWord::U64(location_len as u64));
    }
    let table_label = ctx.data.add_words(words);
    ctx.emitter
        .comment("instrument: register function name table (--instrument)");
    let target = ctx.emitter.target;
    let table_arg = abi::int_arg_reg_name(target, 0);
    let count_arg = abi::int_arg_reg_name(target, 1);
    abi::emit_symbol_address(ctx.emitter, table_arg, &table_label);
    abi::emit_load_int_immediate(ctx.emitter, count_arg, names.len() as i64);
    let entry = target.extern_symbol("elephc_instr_init");
    abi::emit_call_label(ctx.emitter, &entry);
    // Hand the instrumentation the address of the live-heap byte counter
    // (`_gc_live`, what memory_get_usage() returns), so each call it records on
    // the timeline carries the heap's size when it ended. An address rather
    // than the symbol, the same way the sampler gets `_gc_allocs`.
    let live_scratch = abi::int_arg_reg_name(target, 0);
    abi::emit_symbol_address(ctx.emitter, live_scratch, "_gc_live");
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        live_scratch,
        &target.extern_symbol("elephc_instr_live_ptr"),
        0,
    );
    // Publish elephc_instr_io into the runtime slot so I/O builtins (PDO
    // queries) can count operations per function without a compile-time coupling
    // to the instrument crate. The slot stays zero in non-instrument binaries.
    let io_fn = target.extern_symbol("elephc_instr_io");
    let scratch = abi::int_arg_reg_name(target, 0);
    abi::emit_symbol_address(ctx.emitter, scratch, &io_fn);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_instr_io_fn"), 0);
    // Companion slot: elephc_instr_query, so the PDO bridge can report each
    // query's SQL text (the N+1 view) the same pay-for-use way as the counter.
    let query_fn = target.extern_symbol("elephc_instr_query");
    abi::emit_symbol_address(ctx.emitter, scratch, &query_fn);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_instr_query_fn"), 0);
    // Third slot: elephc_instr_wait, so the bridge can report how long a driver
    // call actually blocked — the DB-wait split of each function's wall time.
    let wait_fn = target.extern_symbol("elephc_instr_wait");
    abi::emit_symbol_address(ctx.emitter, scratch, &wait_fn);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_instr_wait_fn"), 0);
    // Network slots remain separate so HTTP requests never inflate DB query or wait metrics.
    let network_fn = target.extern_symbol("elephc_instr_network");
    abi::emit_symbol_address(ctx.emitter, scratch, &network_fn);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_instr_network_fn"),
        0,
    );
    let network_wait_fn = target.extern_symbol("elephc_instr_network_wait");
    abi::emit_symbol_address(ctx.emitter, scratch, &network_wait_fn);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_instr_network_wait_fn"),
        0,
    );
    // Fourth slot: elephc_instr_trace_begin, so the web bridge can open each
    // request's W3C trace context (distributed profiling).
    let trace_fn = target.extern_symbol("elephc_instr_trace_begin");
    abi::emit_symbol_address(ctx.emitter, scratch, &trace_fn);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, &target.extern_symbol("elephc_instr_trace_fn"), 0);
    // Fifth slot: elephc_instr_throw, called from the runtime's single throw
    // helper. A throw is rare, so this costs nothing per call and supplies the
    // two facts the exit hook was guessing at — that an unwind happened, and
    // when it began.
    let throw_fn = target.extern_symbol("elephc_instr_throw");
    abi::emit_symbol_address(ctx.emitter, scratch, &throw_fn);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_instr_throw_fn"),
        0,
    );
    // Sixth slot: elephc_instr_unpark, called from the runtime's suspend helper
    // on the paths that raise instead of returning. Those are the only ways a
    // parked activation can reach a PHP handler without its resume hook, and the
    // helper is shared by every coroutine — so it has no function id, and it
    // passes the running coroutine instead, which is what the park recorded.
    let unpark_fn = target.extern_symbol("elephc_instr_unpark");
    abi::emit_symbol_address(ctx.emitter, scratch, &unpark_fn);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_instr_unpark_fn"),
        0,
    );
    let request = target.extern_symbol("elephc_instr_request");
    abi::emit_symbol_address(ctx.emitter, scratch, &request);
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        scratch,
        &target.extern_symbol("elephc_instr_request_fn"),
        0,
    );
    // Let the environment decide whether the hooks are live for this run.
    abi::emit_call_label(ctx.emitter, &target.extern_symbol("elephc_instr_boot"));
    // Tell the runtime its numbers describe a subset, so the report can say that
    // self time now absorbs uninstrumented callees rather than presenting the same
    // columns as the full mode.
    if ctx.shared.instrument.is_partial() {
        abi::emit_call_label(ctx.emitter, &target.extern_symbol("elephc_instr_partial"));
    }

}

/// Registers the top-level exact frame before main's name table is emitted.
///
/// Full instrumentation always covers `{main}`. Selective instrumentation keeps
/// its existing pay-for-only-what-was-named contract and includes the root only
/// when `{main}` itself is selected.
fn register_main_instr(ctx: &mut FunctionContext<'_>) {
    const MAIN_NAME: &str = "{main}";
    if !ctx.shared.instrument.covers(MAIN_NAME) {
        return;
    }
    let id = ctx.shared.register_instr(MAIN_NAME.to_string());
    ctx.instr_id = Some(id);
}

/// Emits entry for an instrumentation id already registered on this context.
fn emit_registered_instr_enter(ctx: &mut FunctionContext<'_>) {
    let Some(id) = ctx.instr_id else {
        return;
    };
    ctx.emitter.comment("instrument: enter (--instrument)");
    emit_instr_hook_call(ctx, "elephc_instr_enter", id);
}

/// Emits the `--instrument` entry hook at the end of a user function's prologue:
/// registers the function (assigning its id), records the id on the context for
/// the epilogue, and calls `elephc_instr_enter(id)`. Private PHP implementation
/// variants reuse their source identity; synthetic scaffolding stays uninstrumented.
/// `{main}` is registered by its dedicated
/// process/web prologue before the name table is initialized.
fn emit_instr_enter(ctx: &mut FunctionContext<'_>) {
    // Source implementation variants share the PHP identity. A selective set hooks
    // only the source functions it names — the rest run at full speed.
    if !ctx.function.has_source_identity() || !ctx.shared.instrument.covers(ctx.function.display_name()) {
        return;
    }
    let id = ctx.shared.register_instr(ctx.function.display_name().to_owned());
    if let Some(location) = function_declaration_location(ctx) {
        ctx.shared.note_instr_location(id, location);
    }
    ctx.instr_id = Some(id);
    emit_registered_instr_enter(ctx);
}

/// Where the function being emitted is declared, as `path:line`: the file and
/// first line of its own source instructions. The profile uses it to say which
/// file a query came from. `None` for a body with no source span (synthetic).
fn function_declaration_location(ctx: &FunctionContext<'_>) -> Option<String> {
    let span = ctx
        .function
        .instructions
        .iter()
        .filter_map(|inst| inst.span)
        .filter(|span| span.is_from_source() && span.line > 0)
        .min_by_key(|span| span.line)?;
    let path = ctx
        .module
        .source_paths
        .get(&span.source_id())
        .cloned()
        .or_else(|| ctx.module.source_path.clone())?;
    Some(format!("{path}:{}", span.line))
}

/// Emits the `--instrument` exit hook for one return path. Preserves the return
/// value across the call (the hook clobbers the ABI result register).
fn emit_instr_exit(ctx: &mut FunctionContext<'_>) {
    if !ctx.shared.instrument.is_on() {
        return;
    }
    let Some(id) = ctx.instr_id else {
        return;
    };
    ctx.emitter.comment("instrument: exit (--instrument)");
    let return_ty = if ctx.function.flags.by_ref_return {
        PhpType::Pointer(None)
    } else {
        ctx.function.return_php_type.codegen_repr()
    };
    let preserves_return = !matches!(return_ty, PhpType::Void | PhpType::Never);
    if preserves_return {
        push_return_value(ctx, &return_ty);
    }
    emit_instr_hook_call(ctx, "elephc_instr_exit", id);
    if preserves_return {
        pop_return_value(ctx, &return_ty);
    }
}

/// Emits the `--instrument` hook that parks this activation across a coroutine's
/// stack switch, preserving `live` registers across the call.
///
/// A `yield` and a `Fiber::suspend` do not return: they switch stacks, so the
/// enter hook's frame stays open across everything the consumer does next. The
/// runtime then reads it as the caller of the consumer's next call and charges
/// the consumer's whole cost to it — measured on four lines of PHP, a generator
/// body that ran 23 us reported 99.8% inclusive time and an edge to a function
/// it never called.
///
/// Emitted at the switch and not before it, with the outgoing arguments already
/// staged, so what the suspension itself costs to set up — boxing the yielded
/// value allocates — is still charged to the body that is doing it.
pub(super) fn emit_instr_suspend(ctx: &mut FunctionContext<'_>, live: &[&'static str]) {
    emit_instr_coroutine_hook(ctx, "elephc_instr_suspend", "suspend", live);
}

/// Emits the `--instrument` hook that unparks this activation where a resumed
/// coroutine picks up, preserving `live` registers across the call.
///
/// Placed immediately after the switch returns, which is that point: the value
/// the resume delivered is in the result register and is what `live` protects.
pub(super) fn emit_instr_resume(ctx: &mut FunctionContext<'_>, live: &[&'static str]) {
    emit_instr_coroutine_hook(ctx, "elephc_instr_resume", "resume", live);
}

/// Shared body of the two coroutine hooks.
///
/// Nothing at all is emitted for a function the instrumentation does not cover,
/// including the saves — `instr_id` is set by the enter hook, so a body without
/// one has no frame to park and the pushes would bracket a call that never
/// happens.
fn emit_instr_coroutine_hook(
    ctx: &mut FunctionContext<'_>,
    hook: &str,
    label: &str,
    live: &[&'static str],
) {
    if !ctx.shared.instrument.is_on() {
        return;
    }
    let Some(id) = ctx.instr_id else {
        return;
    };
    ctx.emitter
        .comment(&format!("instrument: {label} (--instrument)"));
    for reg in live {
        abi::emit_push_reg(ctx.emitter, reg);
    }
    emit_instr_hook_args(ctx, id);
    // A fifth argument these two take and the enter/exit pair does not: WHICH
    // coroutine this is, read from the runtime's own `_fiber_current`.
    //
    // The frame pointer says which ACTIVATION and this says which SUSPENSION,
    // and only the second can be had from inside the suspend helper — which is
    // where it is needed, because that helper does not always return. Loaded
    // last for the same reason the frame pointer is: the symbol loads above
    // borrow a scratch register, and this one must survive to the call.
    let coro_arg = abi::int_arg_reg_name(ctx.emitter.target, 4);
    abi::emit_load_symbol_to_reg(ctx.emitter, coro_arg, "_fiber_current", 0);
    let entry = ctx.emitter.target.extern_symbol(hook);
    abi::emit_call_label(ctx.emitter, &entry);
    for reg in live.iter().rev() {
        abi::emit_pop_reg(ctx.emitter, reg);
    }
}

/// Loads `id` into the first integer argument register, the program's live
/// allocation counter (`_gc_allocs`) into the second, the free counter
/// (`_gc_frees`) into the third, and this activation's frame pointer into the
/// fourth, then calls a `elephc_instr_*` hook. Reading both counters at the call
/// site lets the runtime attribute allocations — and net retained objects
/// (allocs minus frees) — per function exactly the way it attributes time.
///
/// The frame pointer is what tells the runtime WHICH activation this is. An id
/// alone cannot: two activations of a recursive function are the same thing to
/// it, so an exception caught across them was charged to whichever frame the
/// search found first, and an exit for an activation past the shadow-stack cap
/// was indistinguishable from an exit for one that was tracked. Both were known
/// defects with the same cause, and both close here.
///
/// It costs one `mov`. Every emitted function establishes a frame pointer in its
/// prologue — unconditionally; there is no leaf or frameless variant — the enter
/// hook runs last in that prologue and the exit hook first in the epilogue,
/// before the teardown, so the register already holds this activation's own frame
/// address at both sites. Live frames have distinct addresses by construction,
/// which is exactly the property the runtime needs and the only one it uses.
///
/// What the runtime does NOT get for free is that a returned frame's address is
/// handed back out, and its shadow stack can hold frames that have returned —
/// an unwind leaves them until the catcher exits. Resolving that is the
/// runtime's business, not this emission's; see `Frame::fp` and `dropped_fps`
/// in `elephc-instr`.
fn emit_instr_hook_call(ctx: &mut FunctionContext<'_>, hook: &str, id: usize) {
    emit_instr_hook_args(ctx, id);
    let entry = ctx.emitter.target.extern_symbol(hook);
    abi::emit_call_label(ctx.emitter, &entry);
}

/// Places the four arguments every `elephc_instr_*` hook takes, without calling
/// one. Split out because the coroutine hooks take a fifth.
pub(super) fn emit_instr_hook_args(ctx: &mut FunctionContext<'_>, id: usize) {
    let target = ctx.emitter.target;
    let id_arg = abi::int_arg_reg_name(target, 0);
    abi::emit_load_int_immediate(ctx.emitter, id_arg, id as i64);
    let allocs_arg = abi::int_arg_reg_name(target, 1);
    abi::emit_load_symbol_to_reg(ctx.emitter, allocs_arg, "_gc_allocs", 0);
    let frees_arg = abi::int_arg_reg_name(target, 2);
    abi::emit_load_symbol_to_reg(ctx.emitter, frees_arg, "_gc_frees", 0);
    // Last, because the symbol loads above borrow a scratch register and this
    // one must survive to the call.
    let frame_arg = abi::int_arg_reg_name(target, 3);
    let frame_ptr = abi::frame_pointer_reg(ctx.emitter);
    ctx.emitter
        .instruction(&format!("mov {frame_arg}, {frame_ptr}"));
}

/// Finalizes the active exact profile before a generated terminal path exits.
///
/// The current function id and frame pointer let the runtime identify the
/// precise activation even under recursion; an uninstrumented current function
/// uses the sentinel id and the runtime drains the tracked ancestors directly.
pub(super) fn emit_instr_terminate(ctx: &mut FunctionContext<'_>) {
    if !ctx.shared.instrument.is_on() {
        return;
    }
    let target = ctx.emitter.target;
    let current_id = ctx.instr_id.map_or(u32::MAX, |id| id as u32);
    emit_instr_hook_args(ctx, current_id as usize);
    let entry = target.extern_symbol("elephc_instr_terminate");
    abi::emit_call_label(ctx.emitter, &entry);
}

/// Emits the `--instrument` exit dump call at main's epilogue (and per `--web`
/// request): writes the exact per-function table and edges to stderr.
fn emit_instr_dump(ctx: &mut FunctionContext<'_>) {
    if !ctx.shared.instrument.is_on() {
        return;
    }
    ctx.emitter
        .comment("instrument: dump exact per-function profile to stderr (--instrument)");
    let entry = ctx.emitter.target.extern_symbol("elephc_instr_dump");
    abi::emit_call_label(ctx.emitter, &entry);
}

/// Emits the `--counters` prologue increment for one compiled PHP function and
/// registers it for the exit dump.
///
/// Placed with the stack guard, before the parameter spill: only scratch
/// registers are touched (AArch64 x9/x10, x86_64 r10), so the incoming ABI
/// arguments are undisturbed. The count is a plain load/add/store; a lost
/// update under threads costs a tick of precision, never correctness. Private
/// PHP variants share their source counter, while synthetic scaffolding stays
/// uncounted. Main has its own prologue and does not register an extra entry.
fn emit_call_counter_increment(ctx: &mut FunctionContext<'_>, entry_label: &str) {
    if !ctx.shared.counters || !ctx.function.has_source_identity() {
        return;
    }
    let name = ctx.function.display_name().to_owned();
    let slot = if let Some((_, slot)) = ctx.shared.counter_registry().iter().find(|(registered, _)| *registered == name) {
        slot.clone()
    } else {
        let slot = ctx.data.add_comm(format!("_elephc_cnt{}", entry_label), 8);
        ctx.shared.register_counter(name, slot.clone());
        slot
    };
    ctx.emitter.comment("call counter (--counters)");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", &slot);
            ctx.emitter.instruction("ldr x10, [x9]");                           // load the current function call count
            ctx.emitter.instruction("add x10, x10, #1");                        // increment the function call count
            ctx.emitter.instruction("str x10, [x9]");                           // publish the updated function call count
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r10", &slot);
            ctx.emitter.instruction("inc qword ptr [r10]");                     // increment the function call count in place
        }
    }
}

/// Emits the `--counters` exit dump: one `elephc-counters: <name> <count>` line
/// per counted function, written to stderr like the gc-stats report.
///
/// Rendered from the shared registry, which is complete because main — the only
/// emitter of this dump — is generated after every other function.
fn emit_counters_dump(ctx: &mut FunctionContext<'_>) {
    ctx.emitter
        .comment("counters: print exact per-function call counts to stderr");
    let registry: Vec<(String, String)> = ctx.shared.counter_registry().to_vec();
    let int_result_reg = abi::int_result_reg(ctx.emitter);
    for (name, symbol) in registry {
        let line = format!("elephc-counters: {} ", name);
        let (label, len) = ctx.data.add_string(line.as_bytes());
        emit_write_literal_stderr(ctx.emitter, &label, len);
        abi::emit_load_symbol_to_reg(ctx.emitter, int_result_reg, &symbol, 0);
        abi::emit_call_label(ctx.emitter, "__rt_itoa");
        emit_write_current_string_stderr(ctx.emitter);
        let (newline_label, _) = ctx.data.add_string(b"\n");
        emit_write_literal_stderr(ctx.emitter, &newline_label, 1);
    }
}

/// Emits the `--gc-stats` allocation summary to stderr.
///
/// Called from both the exit-based main epilogue and, under `--web`, the
/// per-request handler epilogue — a server never reaches the former.
fn emit_gc_stats(ctx: &mut FunctionContext<'_>) {
    ctx.emitter
        .comment("gc-stats: print allocation statistics to stderr");
    let (allocs_label, allocs_len) = ctx.data.add_string(b"GC: allocs=");
    emit_write_literal_stderr(ctx.emitter, &allocs_label, allocs_len);
    let int_result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, int_result_reg, "_gc_allocs", 0);
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    emit_write_current_string_stderr(ctx.emitter);
    let (frees_label, frees_len) = ctx.data.add_string(b" frees=");
    emit_write_literal_stderr(ctx.emitter, &frees_label, frees_len);
    abi::emit_load_symbol_to_reg(ctx.emitter, int_result_reg, "_gc_frees", 0);
    abi::emit_call_label(ctx.emitter, "__rt_itoa");
    emit_write_current_string_stderr(ctx.emitter);
    let (newline_label, _) = ctx.data.add_string(b"\n");
    emit_write_literal_stderr(ctx.emitter, &newline_label, 1);
}

/// Emits a path-specific epilogue for one user-function return terminator.
pub(super) fn emit_function_return_epilogue(
    ctx: &mut FunctionContext<'_>,
    skip_return_slot: Option<LocalSlotId>,
    return_ownership: super::return_ownership::ReturnOwnershipStatus,
) {
    return_epilogues::emit(ctx, skip_return_slot, return_ownership);
}

/// Emits the shared epilogue for a direct-callable user function.
pub(super) fn emit_function_epilogue(ctx: &mut FunctionContext<'_>) {
    if ctx.epilogue_emitted {
        return;
    }
    let label = ctx
        .epilogue_label
        .clone()
        .expect("codegen bug: user function has no epilogue label");
    ctx.emitter.label(&label);
    emit_backtrace_reader_retire(ctx);
    emit_function_local_epilogue_cleanup(ctx, None, None);
    emit_exception_activation_pop(ctx);
    emit_callee_saved_restores(ctx);
    super::return_ownership::emit_status(ctx.emitter, true);
    abi::emit_frame_restore(ctx.emitter, ctx.frame_size);
    abi::emit_return(ctx.emitter);
    ctx.epilogue_emitted = true;
}

/// Rounds a byte count up to a 16-byte stack alignment boundary.
fn align_to_16(bytes: usize) -> usize {
    (bytes + 15) & !15
}

/// Stores the OS argument count into `$argc` when the EIR main function has that local.
fn store_argc_local_if_present(ctx: &mut FunctionContext<'_>) {
    let Some((argc_slot, argc_ty)) = ctx
        .function
        .locals
        .iter()
        .find(|local| local.name.as_deref() == Some("argc"))
        .map(|local| (local.id, local.php_type.codegen_repr()))
    else {
        return;
    };
    let Ok(offset) = ctx.local_offset(argc_slot) else {
        return;
    };
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, "_global_argc", 0);
    if matches!(argc_ty, PhpType::Mixed | PhpType::Union(_)) {
        // This implicit heap writer is absent from the EIR StoreLocal proof.
        ctx.numeric_frame_only_slots.remove(&argc_slot);
        emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    }
    abi::store_at_offset(ctx.emitter, result_reg, offset);
}

/// Builds and stores the PHP `$argv` array when the EIR main function has that local.
fn store_argv_local_if_present(ctx: &mut FunctionContext<'_>) {
    let Some((argv_slot, argv_ty)) = ctx
        .function
        .locals
        .iter()
        .find(|local| local.name.as_deref() == Some("argv"))
        .map(|local| (local.id, local.php_type.codegen_repr()))
    else {
        return;
    };
    let Ok(offset) = ctx.local_offset(argv_slot) else {
        return;
    };
    let array_ty = argv_array_type();
    ctx.emitter.comment("build $argv array from OS argv");
    abi::emit_call_label(ctx.emitter, "__rt_build_argv");
    if matches!(argv_ty, PhpType::Mixed | PhpType::Union(_)) {
        // Preserve retirement of the process-owned array box before an EIR overwrite.
        ctx.numeric_frame_only_slots.remove(&argv_slot);
        crate::codegen_support::emit_box_current_owned_value_as_mixed(ctx.emitter, &array_ty);
    }
    abi::emit_store(ctx.emitter, &argv_ty, offset);
}

/// Initializes program-global `$argc` storage for eval or static `global $argc`.
fn store_argc_global_if_needed(ctx: &mut FunctionContext<'_>) {
    if !superglobal_storage_needed(ctx, "argc") {
        return;
    }
    let symbol = ir_global_symbol("argc");
    ctx.data.add_comm(symbol.clone(), PhpType::Mixed.stack_size().max(8));
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result_reg, "_global_argc", 0);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Mixed, false);
    let marker = ir_global_written_symbol("argc");
    ctx.data.add_comm(marker.clone(), 8);
    abi::emit_store_imm_to_symbol(ctx.emitter, &marker, 0, 1);
}

/// Initializes program-global `$argv` storage for eval or static `global $argv`.
fn store_argv_global_if_needed(ctx: &mut FunctionContext<'_>) {
    if !superglobal_storage_needed(ctx, "argv") {
        return;
    }
    let symbol = ir_global_symbol("argv");
    let array_ty = argv_array_type();
    ctx.data.add_comm(symbol.clone(), array_ty.stack_size().max(8));
    ctx.emitter.comment("build global $argv array from OS argv");
    abi::emit_call_label(ctx.emitter, "__rt_build_argv");
    crate::codegen_support::emit_box_current_owned_value_as_mixed(ctx.emitter, &array_ty);
    abi::emit_store_result_to_symbol(ctx.emitter, &symbol, &PhpType::Mixed, false);
    let marker = ir_global_written_symbol("argv");
    ctx.data.add_comm(marker.clone(), 8);
    abi::emit_store_imm_to_symbol(ctx.emitter, &marker, 0, 1);
}

/// Returns true when a process superglobal needs program-global storage.
fn superglobal_storage_needed(ctx: &FunctionContext<'_>, name: &str) -> bool {
    ctx.module.required_runtime_features.eval_bridge
        || ctx
            .module
            .data
            .global_names
            .iter()
            .any(|candidate| candidate == name)
}

/// Returns the PHP storage type for `$argv`.
fn argv_array_type() -> PhpType {
    PhpType::Array(Box::new(PhpType::Str))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod web_abi_tests;
