//! Purpose:
//! Materializes the active AOT PHP frame for Core backtrace builtins.
//!
//! Called from:
//! - `super::lower_core_builtin()` for `debug_backtrace()` and `debug_print_backtrace()`.
//!
//! Key details:
//! - The process entry frame is not PHP-visible, matching php-src backtraces.
//! - A call site is one word: the line, and above bit 32 the number of its file in the module's
//!   `source_files` (zero, the entry script, throughout a program without includes).
//! - Arguments are read from their current local slots and copied into fresh Mixed storage.
//! - Negative limits produce no frames, while zero means no explicit limit.

use crate::codegen::platform::Arch;
use crate::codegen::{
    abi, emit_array_value_type_stamp, emit_box_current_owned_value_as_mixed,
    emit_box_current_value_as_mixed, Result,
};
use crate::codegen_support::runtime::{VARIADIC_BOXED, VARIADIC_NAMED_ONLY, VARIADIC_SENSITIVE};
use crate::ir::Immediate;
use crate::ir::Instruction;
use crate::ir::Op;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;
use super::super::expect_operand;

const DEBUG_BACKTRACE_IGNORE_ARGS: i64 = 2;
const DEBUG_BACKTRACE_PROVIDE_OBJECT: i64 = 1;
const TRACE_STATE_BYTES: usize = 48;
const TRACE_CURSOR_OFFSET: usize = 0;
const TRACE_LIMIT_OFFSET: usize = 8;
const TRACE_COUNT_OFFSET: usize = 16;
const TRACE_OPTIONS_OFFSET: usize = 24;
const TRACE_ARRAY_OFFSET: usize = 32;
/// The coroutine whose frames are being walked, or zero on the main stack.
const TRACE_COROUTINE_OFFSET: usize = 40;
const PRINT_TRACE_STATE_BYTES: usize = 48;
const CALLBACK_LINE_OFFSET: usize = 0;
const CALLBACK_OPTIONS_OFFSET: usize = 8;
const CALLBACK_ARG_COUNT_OFFSET: usize = 16;
const CALLBACK_PRINT_INDEX_OFFSET: usize = 24;
const CALLBACK_PRINT_ARG_COUNT_OFFSET: usize = 32;
const CALLBACK_FILE_OFFSET: usize = 40;

/// Reads the nearest suspended source call site without materializing a PHP backtrace array.
pub(super) fn lower_diagnostic_caller_line(ctx: &mut FunctionContext<'_>) {
    let arm = ctx.emitter.target.arch == Arch::AArch64;
    let result = abi::int_result_reg(ctx.emitter);
    let cursor = abi::secondary_scratch_reg(ctx.emitter);
    let limit = abi::tertiary_scratch_reg(ctx.emitter);
    let scan = ctx.next_label("diagnostic_caller_scan");
    let next = ctx.next_label("diagnostic_caller_next");
    let empty = ctx.next_label("diagnostic_caller_empty");
    let done = ctx.next_label("diagnostic_caller_done");
    // -- initialize the activation cursor and source-coordinate bound --
    abi::emit_load_symbol_to_reg(ctx.emitter, cursor, "_exc_call_frame_top", 0);
    abi::emit_load_int_immediate(ctx.emitter, limit, i64::from(crate::span::SYNTHETIC_LINE_BASE));
    // -- scan suspended frames for the nearest real PHP call site --
    ctx.emitter.label(&scan);
    ctx.emitter.instruction(&if arm { format!("cmp {cursor}, #0") } else { format!("test {cursor}, {cursor}") }); // detect the end of the activation chain
    ctx.emitter.instruction(&format!("{} {empty}", if arm { "b.eq" } else { "jz" })); // fall back when no source caller remains
    abi::emit_load_from_address(ctx.emitter, result, cursor, 16);
    ctx.emitter.instruction(&format!("cmp {result}, {cursor}"));                // ownership guards are 32-byte records without a source-line field
    ctx.emitter.instruction(&format!("{} {next}", if arm { "b.eq" } else { "je" })); // skip guards before reading the larger PHP activation layout
    ctx.emitter.instruction(&if arm { format!("ldr w0, [{cursor}, #32]") } else { format!("mov eax, DWORD PTR [{cursor} + 32]") }); // the low half of the call site is its line
    ctx.emitter.instruction(&if arm { format!("cmp {result}, #0") } else { format!("test {result}, {result}") }); // skip frames with no source coordinate
    ctx.emitter.instruction(&format!("{} {next}", if arm { "b.eq" } else { "jz" })); // continue past generated frame entries
    ctx.emitter.instruction(&format!("cmp {result}, {limit}"));                 // distinguish real PHP lines from synthetic AST identities
    ctx.emitter.instruction(&format!("{} {done}", if arm { "b.lo" } else { "jb" })); // retain the nearest real call-site line
    ctx.emitter.label(&next);
    abi::emit_load_from_address(ctx.emitter, cursor, cursor, 0);
    abi::emit_jump(ctx.emitter, &scan);
    // -- return an unknown line only when no source frame survives --
    ctx.emitter.label(&empty);
    abi::emit_load_int_immediate(ctx.emitter, result, 0);
    ctx.emitter.label(&done);
}

/// Publishes the source file/line read by a warning emitted on this instruction's cold path.
pub(super) fn publish_diagnostic_site(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    if inst.span.is_some_and(|span| !span.is_from_source())
        || crate::codegen::shared_property_read::reports_caller_site(ctx)
    {
        return;
    }
    publish_span_site(ctx, inst.span);
}

/// Publishes the file and line of `span` as the current diagnostic site.
///
/// The span knows which physical file its coordinates belong to, including a file reached
/// through `include`/`require`, so the diagnostic names that file instead of the program entry.
fn publish_span_site(ctx: &mut FunctionContext<'_>, span: Option<crate::span::Span>) {
    let scratch = abi::int_result_reg(ctx.emitter);
    let span_file = span.and_then(|span| ctx.module.source_paths.get(&span.source_id()).cloned());
    // The entry file already has a canonical data symbol; reuse it instead of adding a
    // second copy of the same path (and keep it out of the per-site data block).
    if let Some(file) = span_file.filter(|file| {
        ctx.module.source_path.as_deref() != Some(file.as_str())
    }) {
        let (label, len) = ctx.data.add_string(file.as_bytes());
        abi::emit_symbol_address(ctx.emitter, scratch, &label);
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file", 0);
        abi::emit_load_int_immediate(ctx.emitter, scratch, len as i64);
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file_len", 0);
    } else {
        abi::emit_symbol_address(ctx.emitter, scratch, "_script_source_file");
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file", 0);
        abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_script_source_file_len", 0);
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_file_len", 0);
    }
    abi::emit_load_int_immediate(ctx.emitter, scratch, i64::from(span.map_or(0, |span| span.reported_line())));
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_line", 0);
}

/// Publishes the caller's source site before a nested PHP call so the callee's activation can record it.
pub(super) fn prepare_call_site(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(
            crate::ir::RuntimeCallTarget::Function(
                crate::ir::RuntimeFnId::ArraySumIntCached
            )
        ))
    ) {
        return Ok(());
    }
    publish_call_site(ctx, inst)
}

/// Publishes the call site on the warning branch of a deferred cached dispatch.
pub(super) fn prepare_deferred_call_site(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    // The deferred branch runs on a cold path that rejoins the hot path: a site cached by the hot
    // path must not suppress this publication, and nothing published here is valid after the join.
    ctx.alloc_site_line = None;
    let result = publish_call_site(ctx, inst);
    ctx.alloc_site_line = None;
    result
}

/// Publishes the diagnostic and backtrace metadata for one instruction.
fn publish_call_site(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    // Local retirement cannot emit its own PHP warning. A nested destructor publishes its
    // source location from its own frame, so eagerly updating diagnostics here only burdens
    // scalar Mixed rebinds whose fast path cannot invoke PHP code.
    // The int boundary conversions publish their own site on the string branch that can warn,
    // which keeps the hot int path free of it.
    let warns_at_call_site = inst.effects.contains(crate::ir::Effects::MAY_WARN)
        && !matches!(
            inst.op,
            Op::ReleaseLocalRefCell | Op::ReleaseLocalSlot | Op::ReleaseRawLocalSlot
                | Op::EnumBackingStringToInt | Op::EnumBackingMixedToInt | Op::ReturnBoundaryMixedToInt
        );
    // Injected prelude code is an internal function's body: php-src reports its notices at
    // the user's call site, so publishing the prelude's synthetic span here would overwrite
    // the location the entering call just published.
    // A call without a position stands for a line that was published before it.
    let compiler_generated = inst.span.is_some_and(|span| !span.is_from_source() || span.line == 0)
        || crate::codegen::shared_property_read::reports_caller_site(ctx);
    if instruction_may_enter_php_frame(ctx, inst) || warns_at_call_site {
        // The callee (or the warning handler) publishes its own sites over this one.
        ctx.alloc_site_line = None;
        if !compiler_generated {
            publish_span_site(ctx, inst.span);
        }
    } else if allocates_outside_a_call(inst) {
        if !compiler_generated {
            publish_allocation_site(ctx, inst);
        }
    } else if !preserves_published_site(inst) {
        ctx.alloc_site_line = None;
    }
    if !ctx.backtrace_enabled
        || !(instruction_may_enter_php_frame(ctx, inst) || may_run_implicit_method(ctx, inst))
    {
        return Ok(());
    }
    // A call without a position is made by a generated adapter (a constructor entry, a callable
    // wrapper): its callee was called from the line that entered the adapter, already published.
    let Some(site) = inst.span.filter(|span| span.line > 0).map(|span| ctx.module.packed_site(span)) else {
        return Ok(());
    };
    let scratch = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, scratch, site);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_backtrace_next_line", 0);

    // The callee's prologue copies this site into its own activation (`[32]`) and installs its
    // function-level frame reader (`[24]`); a call site must never overwrite either word, or every
    // frame would report the line of its own next call instead of the line it was called from.
    Ok(())
}

/// Returns whether an instruction can grow the heap or the concat buffer without being a call.
///
/// A concatenation, an interpolation, a scalar-to-string conversion or an array append is not a
/// PHP call, yet it can exhaust `memory_limit`; the memory-exhausted fatal reads the last
/// published diagnostic site, so these operations publish theirs like a call does. The set is an
/// explicit list, not "any allocation effect": checked integer arithmetic and local-slot releases
/// carry those bits too (some carry every bit), cannot raise the fatal, and are hot. `$s++` on a
/// string lives on the cold generic path of an increment and grows a value by one byte, so it is
/// left out as well.
fn allocates_outside_a_call(inst: &Instruction) -> bool {
    matches!(
        inst.op,
        Op::StrConcat
            | Op::StrInterpolate
            | Op::StrAppend
            | Op::IToStr
            | Op::ArrayPush
            | Op::HashAppend
            | Op::MixedArrayAppend
    )
}

/// Returns whether an instruction cannot run PHP code, so a site published before it stays live.
///
/// Anything that can refcount-release a value (a destructor), throw, warn or print may enter a
/// frame that publishes its own site, so only plain local/heap traffic and allocation qualify.
fn preserves_published_site(inst: &Instruction) -> bool {
    use crate::ir::Effects;
    let may_run_php = Effects::REFCOUNT_OP
        .union(Effects::MAY_THROW)
        .union(Effects::MAY_WARN)
        .union(Effects::MAY_FATAL)
        .union(Effects::OUTPUT)
        .union(Effects::WRITES_GLOBAL)
        .union(Effects::WRITES_PROCESS)
        .union(Effects::BLOCKING_IO)
        .union(Effects::NETWORK_IO)
        .union(Effects::MAY_DEOPT);
    !inst.effects.intersects(may_run_php)
}

/// Publishes the site of an allocating non-call instruction, once per line within a basic block.
///
/// A module whose spans all belong to the entry file (no `include`, no eval bridge that writes
/// the file slot) stores the line alone: the file slot already names the entry file, or is empty
/// and read as the entry file. Other modules publish file and line together, like a call site.
/// An instruction without a source line publishes nothing rather than claiming line 0.
fn publish_allocation_site(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    let Some(line) = inst.span.map(|span| span.line).filter(|line| *line > 0) else {
        return;
    };
    if ctx.alloc_site_line == Some(line) {
        return;
    }
    let single_file = ctx.module.source_paths.len() <= 1
        && !ctx.module.required_runtime_features.eval_bridge;
    if single_file {
        let scratch = abi::int_result_reg(ctx.emitter);
        abi::emit_load_int_immediate(ctx.emitter, scratch, i64::from(line));
        abi::emit_store_reg_to_symbol(ctx.emitter, scratch, "_php_diagnostic_line", 0);
    } else {
        publish_span_site(ctx, inst.span);
    }
    ctx.alloc_site_line = Some(line);
}

/// Reads the file published by the nearest real PHP call site into the string result registers.
///
/// The zero-initialized slot means "no call site published yet"; the program entry file is the
/// same fallback a span-less diagnostic uses.
pub(super) fn lower_diagnostic_caller_file(ctx: &mut FunctionContext<'_>) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    let fallback = ctx.next_label("diagnostic_caller_file_fallback");
    let done = ctx.next_label("diagnostic_caller_file_done");
    abi::emit_load_symbol_to_reg(ctx.emitter, ptr_reg, "_php_diagnostic_file", 0);
    emit_branch_if_zero(ctx, ptr_reg, &fallback);
    abi::emit_load_symbol_to_reg(ctx.emitter, len_reg, "_php_diagnostic_file_len", 0);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&fallback);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, "_script_source_file");
    abi::emit_load_symbol_to_reg(ctx.emitter, len_reg, "_script_source_file_len", 0);
    ctx.emitter.label(&done);
}

/// Returns whether a runtime call cannot run PHP code, warn, throw or produce output.
///
/// Such a call needs neither a backtrace frame nor a diagnostic-site publication. The
/// effect summary is the shared contract: user-code reaches are excluded by throw/warn/fatal,
/// output, refcount retirement and blocking-I/O bits, and callable or object operands are
/// rejected even when a target summary is incomplete.
fn is_leaf_runtime_call(ctx: &FunctionContext<'_>, inst: &Instruction) -> bool {
    if !matches!(inst.immediate, Some(Immediate::RuntimeCall(_))) {
        return false;
    }
    const USER_CODE: crate::ir::Effects = crate::ir::Effects::MAY_THROW
        .union(crate::ir::Effects::MAY_WARN)
        .union(crate::ir::Effects::MAY_FATAL)
        .union(crate::ir::Effects::OUTPUT)
        .union(crate::ir::Effects::REFCOUNT_OP)
        .union(crate::ir::Effects::BLOCKING_IO)
        .union(crate::ir::Effects::NETWORK_IO);
    if inst.effects.intersects(USER_CODE) {
        return false;
    }
    !inst.operands.iter().any(|&operand| {
        ctx.value_php_type(operand).is_ok_and(|ty| {
            matches!(
                ty.codegen_repr(),
                PhpType::Callable | PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_)
            )
        })
    })
}

/// Returns whether an instruction can synchronously enter another PHP-visible frame.
fn instruction_may_enter_php_frame(ctx: &FunctionContext<'_>, inst: &Instruction) -> bool {
    // The once-flag read/store touches only module-private storage; treating it as a frame
    // entry would publish the declaration location over the user's live call site.
    if inst.op == Op::CoreBuiltin
        && inst.immediate
            == Some(crate::ir::Immediate::I64(
                crate::ir::CoreBuiltinOp::DeprecatedOnceBegin.as_i64(),
            ))
    {
        return false;
    }
    if is_leaf_runtime_call(ctx, inst) {
        return false;
    }
    matches!(
        inst.op,
        Op::Call
            | Op::FunctionVariantCall
            | Op::ClosureBind
            | Op::LanguageConstructCall
            | Op::EvalLiteralCall
            | Op::EvalFunctionCall
            | Op::EvalFunctionCallArray
            | Op::EvalObjectNew
            | Op::RuntimeCall
            | Op::ExternCall
            | Op::ObjectNew
            | Op::DynamicObjectNew
            | Op::DynamicObjectNewMixed
            | Op::DynamicObjectNewWithoutConstructorMixed
            | Op::MethodCall
            | Op::NullsafeMethodCall
            | Op::StaticMethodCall
            | Op::EvalStaticMethodCall
            | Op::ClosureCall
            | Op::ExprCall
            | Op::CallableDescriptorInvoke
            | Op::PipeCall
            | Op::IteratorMethodCall
            | Op::SplRuntimeCall
            | Op::FiberRuntimeCall
            | Op::CoreBuiltin
    ) || inst.op == Op::Cast && inst.effects.contains(crate::ir::Effects::MAY_THROW)
}

/// Publishes a run-time site, its line and file number, as the position of the next call.
pub(super) fn lower_publish_call_line(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let line = abi::int_result_reg(ctx.emitter);
    abi::emit_store_reg_to_symbol(ctx.emitter, line, "_php_backtrace_next_line", 0);
    Ok(())
}

/// Returns whether an operation that is not a call can still run a PHP method.
///
/// Property accessors and hooks, `__toString()` and iterator methods run from an ordinary
/// expression, and their frame names the line of that expression. Only operations on a value that
/// may be an object qualify, and property accesses only in a program that declares an accessor.
fn may_run_implicit_method(ctx: &FunctionContext<'_>, inst: &Instruction) -> bool {
    let accesses_property = matches!(
        inst.op,
        Op::PropGet
            | Op::PropGetForWrite
            | Op::PropSet
            | Op::PropUnset
            | Op::DynamicPropGet
            | Op::DynamicPropSet
            | Op::DynamicPropUnset
            | Op::NullsafePropGet
    );
    if !accesses_property
        && !matches!(inst.op, Op::Cast | Op::EchoValue | Op::LooseEq | Op::LooseNotEq | Op::IterStart | Op::IterNext)
    {
        return false;
    }
    let takes_object = inst.operands.iter().any(|&operand| {
        ctx.value_php_type(operand).is_ok_and(|ty| {
            matches!(
                ty.codegen_repr(),
                PhpType::Object(_) | PhpType::Mixed | PhpType::Union(_) | PhpType::Iterable
            )
        })
    });
    takes_object && (!accesses_property || declares_property_accessor(ctx))
}

/// Returns whether any class of the program reads or writes a property through a method.
fn declares_property_accessor(ctx: &FunctionContext<'_>) -> bool {
    ctx.module.class_infos.values().any(|class| {
        !class.property_hooks.is_empty()
            || ["__get", "__set", "__isset", "__unset"].iter().any(|name| class.methods.contains_key(*name))
    })
}

/// Builds the PHP backtrace array visible at the current AOT call site.
pub(super) fn lower_debug_backtrace(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let limit = expect_operand(inst, 1)?;
    let empty = ctx.next_label("debug_backtrace_empty");
    let done = ctx.next_label("debug_backtrace_done");
    ctx.load_value_to_result(limit)?;
    emit_branch_if_negative(ctx, &empty);
    emit_trace(ctx, expect_operand(inst, 0)?, Some(limit), None)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&empty);
    emit_empty_trace(ctx)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Builds the backtrace of the stack a coroutine runs on.
pub(super) fn lower_coroutine_backtrace(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    emit_trace(ctx, expect_operand(inst, 1)?, None, Some(expect_operand(inst, 0)?))
}

/// Loads the head of a coroutine's activation chain into the integer result register.
///
/// Every coroutine has its own chain: the published one while it runs, else the head its last
/// switch saved.
fn load_coroutine_frame_head(ctx: &mut FunctionContext<'_>, coroutine: crate::ir::ValueId) -> Result<()> {
    let offset = crate::codegen::runtime::FIBER_OWN_CALL_FRAME_OFFSET;
    let suspended = ctx.next_label("coroutine_trace_suspended");
    let done = ctx.next_label("coroutine_trace_head");
    ctx.load_value_to_result(coroutine)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let (object, scratch) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x9"),
        Arch::X86_64 => ("rdi", "r11"),
    };
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, "_fiber_current", 0);
    ctx.emitter.instruction(&format!("cmp {object}, {scratch}"));               // is this the coroutine running now?
    ctx.emitter.instruction(&format!("{} {suspended}", if scratch == "x9" { "b.ne" } else { "jne" })); // a waiting one saved its chain
    abi::emit_load_symbol_to_reg(ctx.emitter, result, "_exc_call_frame_top", 0);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&suspended);
    abi::emit_load_from_address(ctx.emitter, result, object, offset as usize);
    ctx.emitter.label(&done);
    Ok(())
}

/// Walks an activation chain and asks each PHP frame reader to materialize one frame.
///
/// The chain is the running one, or that of `coroutine`; no `limit` means every frame.
fn emit_trace(
    ctx: &mut FunctionContext<'_>,
    options: crate::ir::ValueId,
    limit: Option<crate::ir::ValueId>,
    coroutine: Option<crate::ir::ValueId>,
) -> Result<()> {
    allocate_mixed_array(ctx, 4);
    abi::emit_reserve_temporary_stack(ctx.emitter, TRACE_STATE_BYTES);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_ARRAY_OFFSET,
    );
    ctx.load_value_to_result(options)?;
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_OPTIONS_OFFSET,
    );
    match limit {
        Some(limit) => {
            ctx.load_value_to_result(limit)?;
        }
        None => abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0),
    }
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_LIMIT_OFFSET,
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_COUNT_OFFSET,
    );
    if let Some(coroutine) = coroutine {
        // The trace of one coroutine ends with its own stack.
        abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), TRACE_COROUTINE_OFFSET);
        load_coroutine_frame_head(ctx, coroutine)?;
        abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), TRACE_CURSOR_OFFSET);
    } else {
        start_trace_cursor(ctx);
    }

    let loop_label = ctx.next_label("debug_backtrace_walk");
    let next_label = ctx.next_label("debug_backtrace_next_frame");
    let finish_label = ctx.next_label("debug_backtrace_walk_done");
    ctx.emitter.label(&loop_label);
    emit_trace_limit_guard(ctx, &finish_label);
    let cursor_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, cursor_reg, TRACE_CURSOR_OFFSET);
    emit_branch_if_zero(ctx, cursor_reg, &finish_label);
    emit_skip_owned_guard(ctx, cursor_reg, &next_label);
    let callback_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_from_address(ctx.emitter, callback_reg, cursor_reg, 24);
    emit_branch_if_zero(ctx, callback_reg, &next_label);
    emit_frame_reader_call(ctx, callback_reg);
    append_trace_frame(ctx);
    increment_trace_count(ctx);
    ctx.emitter.label(&next_label);
    advance_trace_cursor(ctx);
    abi::emit_jump(ctx.emitter, &loop_label);
    ctx.emitter.label(&finish_label);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_ARRAY_OFFSET,
    );
    abi::emit_release_temporary_stack(ctx.emitter, TRACE_STATE_BYTES);
    Ok(())
}

/// Stops a trace walk after the requested positive number of visible frames.
fn emit_trace_limit_guard(ctx: &mut FunctionContext<'_>, done: &str) {
    let unlimited = ctx.next_label("debug_backtrace_unlimited");
    let limit_reg = abi::int_result_reg(ctx.emitter);
    let count_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, limit_reg, TRACE_LIMIT_OFFSET);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cbz x0, {unlimited}"));
            abi::emit_load_temporary_stack_slot(ctx.emitter, count_reg, TRACE_COUNT_OFFSET);
            ctx.emitter.instruction(&format!("cmp {count_reg}, x0"));           // compare emitted-frame count with the requested limit
            ctx.emitter.instruction(&format!("b.ge {done}"));                   // stop once the positive limit is reached
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // determine whether zero selected an unlimited trace
            ctx.emitter.instruction(&format!("jz {unlimited}"));                // skip the count guard for an unlimited trace
            abi::emit_load_temporary_stack_slot(ctx.emitter, count_reg, TRACE_COUNT_OFFSET);
            ctx.emitter.instruction(&format!("cmp {count_reg}, rax"));          // compare emitted-frame count with the requested limit
            ctx.emitter.instruction(&format!("jge {done}"));                    // stop once the positive limit is reached
        }
    }
    ctx.emitter.label(&unlimited);
}

/// Skips ownership guards whose offset 24 holds an owner instead of a frame reader.
fn emit_skip_owned_guard(ctx: &mut FunctionContext<'_>, cursor: &str, next: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("ldr x11, [{cursor}, #16]"));      // load the activation self-pointer or an owned-value payload
            ctx.emitter.instruction(&format!("cmp x11, {cursor}"));             // distinguish activation records from ownership guards
            ctx.emitter.instruction(&format!("b.eq {next}"));                   // continue only when this record exposes a frame reader
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp QWORD PTR [{cursor} + 16], {cursor}")); // distinguish activation records from ownership guards
            ctx.emitter.instruction(&format!("je {next}"));                     // continue only when this record exposes a frame reader
        }
    }
}

/// Calls one activation's frame reader with its record and the original options mask.
fn emit_frame_reader_call(ctx: &mut FunctionContext<'_>, callback_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", TRACE_CURSOR_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", TRACE_OPTIONS_OFFSET);
            abi::emit_load_int_immediate(ctx.emitter, "x2", -1);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", TRACE_CURSOR_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", TRACE_OPTIONS_OFFSET);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", -1);
        }
    }
    abi::emit_call_reg(ctx.emitter, callback_reg);
}

/// Appends and releases one owned boxed frame returned by a frame reader.
fn append_trace_frame(ctx: &mut FunctionContext<'_>) {
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &result_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(
                ctx.emitter,
                "x0",
                TRACE_ARRAY_OFFSET + 16,
            );
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(
                ctx.emitter,
                "rdi",
                TRACE_ARRAY_OFFSET + 16,
            );
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    abi::emit_store_to_sp(ctx.emitter, &result_reg, TRACE_ARRAY_OFFSET + 16);
    abi::emit_load_temporary_stack_slot(ctx.emitter, &result_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Increments the number of visible frames already appended to the result.
fn increment_trace_count(ctx: &mut FunctionContext<'_>) {
    let count_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, count_reg, TRACE_COUNT_OFFSET);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("add x0, x0, #1"),             // account for one appended trace frame
        Arch::X86_64 => ctx.emitter.instruction("add rax, 1"),                  // account for one appended trace frame
    }
    abi::emit_store_to_sp(ctx.emitter, count_reg, TRACE_COUNT_OFFSET);
}

/// Puts the walk cursor on the innermost activation of the running stack.
fn start_trace_cursor(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, "_fiber_current", 0);
    abi::emit_store_to_sp(ctx.emitter, result, TRACE_COROUTINE_OFFSET);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, "_exc_call_frame_top", 0);
    abi::emit_store_to_sp(ctx.emitter, result, TRACE_CURSOR_OFFSET);
}

/// Advances the walk cursor to the preceding activation record, crossing from a coroutine to the
/// stack that resumed it.
fn advance_trace_cursor(ctx: &mut FunctionContext<'_>) {
    let cursor_reg = abi::int_result_reg(ctx.emitter);
    let same_stack = ctx.next_label("trace_same_stack");
    abi::emit_load_temporary_stack_slot(ctx.emitter, cursor_reg, TRACE_CURSOR_OFFSET);
    abi::emit_load_from_address(ctx.emitter, cursor_reg, cursor_reg, 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &same_stack);
    let slot = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_temporary_stack_address(ctx.emitter, slot, TRACE_COROUTINE_OFFSET);
    abi::emit_call_label(ctx.emitter, "__rt_coroutine_outer_frames");
    ctx.emitter.label(&same_stack);
    abi::emit_store_to_sp(ctx.emitter, cursor_reg, TRACE_CURSOR_OFFSET);
}

/// Emits the function-level callback that reads the suspended PHP frame's live locals.
///
/// The prologue publishes `label` in the activation record (`[24]`), so every frame on the chain
/// can be walked, including one that never calls anything before it throws. With `materialize`
/// the callback can also build a `debug_backtrace()` frame hash; without it only the print mode
/// used by the uncaught-exception report is emitted, which keeps the per-function size small for
/// programs that never call `debug_backtrace()`.
pub(in crate::codegen) fn emit_function_frame_reader(
    ctx: &mut FunctionContext<'_>,
    label: &str,
    materialize: bool,
) -> Result<()> {
    ctx.emitter.blank();
    ctx.emitter.comment("PHP frame reader for backtraces and uncaught-exception traces");
    // A real symbol, so Mach-O never folds it into its function's addend, but file-local:
    // only the prologue in this object takes its address.
    ctx.emitter.label(label);
    emit_frame_reader_callback(ctx, materialize)
}

/// Emits one callback body that reads the suspended PHP frame's live locals.
fn emit_frame_reader_callback(ctx: &mut FunctionContext<'_>, materialize: bool) -> Result<()> {
    emit_frame_reader_prologue(ctx);
    capture_callback_argument_count(ctx)?;
    if !materialize {
        emit_printed_frame(ctx)?;
        emit_frame_reader_epilogue(ctx);
        return Ok(());
    }
    let materialize_label = ctx.next_label("backtrace_frame_materialize");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_PRINT_INDEX_OFFSET,
    );
    emit_branch_if_negative(ctx, &materialize_label);
    emit_printed_frame(ctx)?;
    emit_frame_reader_epilogue(ctx);
    ctx.emitter.label(&materialize_label);
    allocate_mixed_hash(ctx, 8);
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    // PHP leaves `file` and `line` out of a frame the engine itself called.
    let from_engine = ctx.next_label("backtrace_frame_from_engine");
    emit_branch_if_generated_line(ctx, CALLBACK_LINE_OFFSET + 16, &from_engine);
    load_callback_file(ctx, 16);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    insert_current_boxed_hash_value(ctx, "file");
    insert_callback_line(ctx);
    ctx.emitter.label(&from_engine);
    let (class, function, call_type) = frame_function_parts(ctx);
    insert_boxed_string(ctx, "function", &function);
    // PHP's key order puts the object between the class and the call type.
    if let Some(class) = &class {
        insert_boxed_string(ctx, "class", class);
    }
    insert_callback_object(ctx)?;
    if class.is_some() {
        insert_boxed_string(ctx, "type", call_type);
    }
    insert_callback_arguments(ctx)?;
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::AssocArray {
            key: Box::new(PhpType::Str),
            value: Box::new(PhpType::Mixed),
        },
    );
    emit_frame_reader_epilogue(ctx);
    Ok(())
}

/// Saves callback state and selects the suspended PHP frame pointer for local reads.
fn emit_frame_reader_prologue(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sub sp, sp, #64");                         // reserve callback state and saved frame linkage
            ctx.emitter.instruction("stp x29, x30, [sp, #48]");                 // preserve the callback caller frame
            ctx.emitter.instruction("ldr w9, [x0, #32]");                       // load the source frame's caller line
            ctx.emitter.instruction("str x9, [sp]");                            // save the caller line for frame materialization
            ctx.emitter.instruction("ldr w10, [x0, #36]");                      // load the file number of that line
            ctx.emitter.instruction("str x10, [sp, #40]");                      // save the caller's file number
            ctx.emitter.instruction("str x1, [sp, #8]");                        // save the original debug options mask
            ctx.emitter.instruction("str x2, [sp, #24]");                       // save the materialize or print mode selector
            ctx.emitter.instruction("ldr x29, [x0, #16]");                      // switch local reads to the suspended PHP frame
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("push rbp");                                // preserve the callback caller frame pointer
            ctx.emitter.instruction("sub rsp, 48");                             // reserve callback state with SysV alignment
            ctx.emitter.instruction("mov eax, DWORD PTR [rdi + 32]");           // load the source frame's caller line
            ctx.emitter.instruction("mov QWORD PTR [rsp], rax");                // save the caller line for frame materialization
            ctx.emitter.instruction("mov eax, DWORD PTR [rdi + 36]");           // load the file number of that line
            ctx.emitter.instruction("mov QWORD PTR [rsp + 40], rax");           // save the caller's file number
            ctx.emitter.instruction("mov QWORD PTR [rsp + 8], rsi");            // save the original debug options mask
            ctx.emitter.instruction("mov QWORD PTR [rsp + 24], rdx");           // save the materialize or print mode selector
            ctx.emitter.instruction("mov rbp, QWORD PTR [rdi + 16]");           // switch local reads to the suspended PHP frame
        }
    }
}

/// Restores callback frame linkage while preserving the boxed frame result.
fn emit_frame_reader_epilogue(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldp x29, x30, [sp, #48]");                 // restore the callback caller frame
            ctx.emitter.instruction("add sp, sp, #64");                         // release callback scratch storage
            ctx.emitter.instruction("ret");                                     // return the frame result to the trace walker
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("add rsp, 48");                             // release callback scratch storage
            ctx.emitter.instruction("pop rbp");                                 // restore the callback caller frame pointer
            ctx.emitter.instruction("ret");                                     // return the frame result to the trace walker
        }
    }
}

/// Captures the caller-supplied argument count, or `-1` when every fixed parameter is present.
fn capture_callback_argument_count(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let count_slot = ctx.local_slot_by_name(crate::func_args::HIDDEN_ARGC_PARAM);
    if let Some(count_slot) = count_slot {
        ctx.load_local_to_result(count_slot)?;
        abi::emit_store_to_sp(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            CALLBACK_ARG_COUNT_OFFSET,
        );
        return Ok(());
    }

    let signature = ctx.function.signature.clone();
    let hidden_count = signature
        .as_ref()
        .is_some_and(crate::func_args::sig_collects_optional_arg_count);
    if hidden_count {
        let collector = ctx
            .local_slot_by_name(crate::func_args::HIDDEN_ARGS_PARAM)
            .expect("optional argument-count metadata requires a hidden collector");
        ctx.load_local_to_result(collector)?;
        abi::emit_call_label(ctx.emitter, "__rt_backtrace_arg_list");
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        match ctx.emitter.target.arch {
            Arch::AArch64 => ctx.emitter.instruction("ldr x0, [x0, #24]"),      // load the hidden caller argument count
            Arch::X86_64 => ctx.emitter.instruction("mov rax, QWORD PTR [rax + 24]"), // load the hidden caller argument count
        }
        abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
        let count = match ctx.emitter.target.arch {
            Arch::AArch64 => "x1",
            Arch::X86_64 => "rdi",
        };
        abi::emit_store_to_sp(ctx.emitter, count, CALLBACK_ARG_COUNT_OFFSET + 16);
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_decref_array");
        return Ok(());
    }

    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), -1);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_ARG_COUNT_OFFSET,
    );
    Ok(())
}

/// Branches to `label` when the saved caller line belongs to compiler-generated code.
fn emit_branch_if_generated_line(ctx: &mut FunctionContext<'_>, offset: usize, label: &str) {
    let line = abi::int_result_reg(ctx.emitter);
    let limit = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, line, offset);
    abi::emit_load_int_immediate(ctx.emitter, limit, i64::from(crate::span::SYNTHETIC_LINE_BASE));
    ctx.emitter.instruction(&format!("cmp {line}, {limit}"));                   // does the caller's line lie past every source line?
    let past = match ctx.emitter.target.arch {
        Arch::AArch64 => "b.hs",
        Arch::X86_64 => "jae",
    };
    ctx.emitter.instruction(&format!("{past} {label}"));                        // the engine made this call
}

/// Loads the name of the file the frame was called from into the string result registers.
///
/// `shift` is how far the stack pointer moved since the callback saved its state.
fn load_callback_file(ctx: &mut FunctionContext<'_>, shift: usize) {
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    if ctx.module.source_files.len() <= 1 {
        let file = ctx.module.source_path.as_deref().unwrap_or("Unknown");
        let (label, len) = ctx.data.add_string(file.as_bytes());
        abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
        abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
        return;
    }
    let table = ctx.data.source_file_table(&ctx.module.source_files);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x9", &table);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", CALLBACK_FILE_OFFSET + shift);
            ctx.emitter.instruction("add x9, x9, x10, lsl #4");                 // select the file's two-word row
            ctx.emitter.instruction(&format!("ldp {ptr_reg}, {len_reg}, [x9]")); // load the file name
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "r10", &table);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", CALLBACK_FILE_OFFSET + shift);
            ctx.emitter.instruction("shl r11, 4");                              // every file has a two-word row
            ctx.emitter.instruction("add r10, r11");                            // select the file's row
            ctx.emitter.instruction(&format!("mov {ptr_reg}, QWORD PTR [r10]")); // load the file name's address
            ctx.emitter.instruction(&format!("mov {len_reg}, QWORD PTR [r10 + 8]")); // load the file name's length
        }
    }
}

/// Inserts the dynamic call-site line saved in the activation record.
fn insert_callback_line(ctx: &mut FunctionContext<'_>) {
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_LINE_OFFSET + 16,
    );
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Int);
    insert_current_boxed_hash_value(ctx, "line");
}

/// Inserts `$this` only when PHP's provide-object option is enabled for an instance frame.
fn insert_callback_object(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let Some(slot) = ctx.local_slot_by_name("this") else {
        return Ok(());
    };
    let provide = ctx.next_label("debug_backtrace_provide_object");
    let skip = ctx.next_label("debug_backtrace_skip_object");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_OPTIONS_OFFSET + 16,
    );
    emit_branch_if_bit_set(ctx, DEBUG_BACKTRACE_PROVIDE_OBJECT, &provide);
    abi::emit_jump(ctx.emitter, &skip);
    ctx.emitter.label(&provide);
    ctx.load_local_to_result(slot)?;
    let ty = ctx.local_php_type(slot)?;
    if matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        // A closure created without a receiver captured null, which PHP's frame leaves out.
        // It may also hold the raw null sentinel, which is no cell to read a tag from.
        let tag = abi::secondary_scratch_reg(ctx.emitter);
        crate::codegen_support::sentinels::emit_branch_if_null_container(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            tag,
            &skip,
        );
        abi::emit_load_from_address(ctx.emitter, tag, abi::int_result_reg(ctx.emitter), 0);
        ctx.emitter.instruction(&format!("cmp {tag}, 8"));                      // was null captured in place of a receiver?
        let equal = match ctx.emitter.target.arch {
            Arch::AArch64 => "b.eq",
            Arch::X86_64 => "je",
        };
        ctx.emitter.instruction(&format!("{equal} {skip}"));                    // then the frame has no object
        abi::emit_call_label(ctx.emitter, "__rt_incref");                       // a closure's captured receiver is a borrowed box; the frame owns its own
    } else {
        emit_box_current_value_as_mixed(ctx.emitter, &ty);
    }
    insert_current_boxed_hash_value(ctx, "object");
    ctx.emitter.label(&skip);
    Ok(())
}

/// Inserts a live copy of the source-visible parameters unless arguments were suppressed.
fn insert_callback_arguments(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let skip = ctx.next_label("debug_backtrace_skip_args");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_OPTIONS_OFFSET + 16,
    );
    emit_branch_if_bit_set(ctx, DEBUG_BACKTRACE_IGNORE_ARGS, &skip);
    emit_argument_array_from_live_locals(ctx)?;
    emit_box_current_owned_value_as_mixed(
        ctx.emitter,
        &PhpType::Array(Box::new(PhpType::Mixed)),
    );
    insert_current_boxed_hash_value(ctx, "args");
    ctx.emitter.label(&skip);
    Ok(())
}

/// Builds a fresh indexed Mixed array from the current values of source-visible parameters.
fn emit_argument_array_from_live_locals(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let signature = ctx.function.signature.clone();
    let source_variadic = signature
        .as_ref()
        .and_then(|signature| signature.variadic.clone())
        .filter(|name| name != crate::func_args::HIDDEN_ARGS_PARAM);
    let parameters = signature
        .as_ref()
        .map(|signature| {
            signature
                .params
                .iter()
                .filter(|(name, _)| {
                    name != crate::func_args::HIDDEN_ARGS_PARAM
                        && name != crate::func_args::HIDDEN_ARGC_PARAM
                        && source_variadic.as_deref() != Some(name.as_str())
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    allocate_mixed_array(ctx, parameters.len());
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    for (name, _) in parameters {
        with_live_parameter_slot(ctx, &name, &mut |ctx, slot| append_live_argument(ctx, &name, slot))?;
    }
    if let Some(hidden_args) = ctx.local_slot_by_name(crate::func_args::HIDDEN_ARGS_PARAM) {
        let hidden_ty = ctx.local_php_type(hidden_args)?;
        let element_ty = match hidden_ty {
            PhpType::Array(element_ty) => *element_ty,
            other => {
                return Err(crate::codegen::CodegenIrError::unsupported(format!(
                    "backtrace hidden argument collector PHP type {other:?}"
                )));
            }
        };
        ctx.load_local_to_result(hidden_args)?;
        let starts_with_count = ctx
            .local_slot_by_name(crate::func_args::HIDDEN_ARGC_PARAM)
            .is_some()
            || signature
                .as_ref()
                .is_some_and(crate::func_args::sig_collects_optional_arg_count);
        let sensitive = source_variadic.as_ref().is_some_and(|name| super::backtrace_sensitive::is_sensitive(ctx, name));
        append_argument_array_range(ctx, usize::from(starts_with_count), &element_ty, sensitive)?;
    }
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    trim_argument_array_to_actual_count(ctx);
    Ok(())
}

/// Runs `emit` on the slot that holds a parameter's current value, which can depend on the path taken.
///
/// A parameter the body writes lives in its copy-on-write shadow. Storing a value of another type
/// empties the shadow and moves the name to a new slot. A parameter guard throws before the body
/// fills any of them, when only the incoming slot holds the argument. Emits nothing for a
/// parameter without a slot.
fn with_live_parameter_slot(
    ctx: &mut FunctionContext<'_>,
    name: &str,
    emit: &mut dyn FnMut(&mut FunctionContext<'_>, crate::ir::LocalSlotId) -> Result<()>,
) -> Result<()> {
    let incoming = ctx.local_slot_by_name(name);
    let Some(shadow) = ctx.local_slot_by_name(&format!("{name}#cow")) else {
        return incoming.map_or(Ok(()), |slot| emit(ctx, slot));
    };
    let Some(incoming) = incoming else {
        return emit(ctx, shadow);
    };
    let (emptied, done) = (ctx.next_label("trace_argument_emptied"), ctx.next_label("trace_argument_done"));
    ctx.load_local_to_result(shadow)?;
    abi::emit_branch_if_int_result_zero(ctx.emitter, &emptied);
    emit(ctx, shadow)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&emptied);
    let retyped = ctx.last_local_slot_by_name(name, shadow);
    // The prologue fills the collector after every shadow, so an empty one means no body ran.
    let collector = ctx.local_slot_by_name(crate::func_args::HIDDEN_ARGS_PARAM).or_else(|| {
        let variadic = ctx.function.signature.as_ref()?.variadic.clone()?;
        ctx.local_slot_by_name(&format!("{variadic}#cow"))
    });
    if retyped.is_some() || collector.is_some() {
        let not_entered = ctx.next_label("trace_argument_incoming");
        if let Some(collector) = collector {
            ctx.load_local_to_result(collector)?;
            abi::emit_branch_if_int_result_zero(ctx.emitter, &not_entered);
        }
        // Without a later slot the body unset the parameter, which reads as null.
        emit(ctx, retyped.unwrap_or(shadow))?;
        abi::emit_jump(ctx.emitter, &done);
        ctx.emitter.label(&not_entered);
    }
    emit(ctx, incoming)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Boxes the value a parameter's slot holds and appends it to the array saved on the stack.
fn append_live_argument(ctx: &mut FunctionContext<'_>, name: &str, slot: crate::ir::LocalSlotId) -> Result<()> {
    let ty = ctx.load_local_to_result(slot)?;
    let borrowed_box = matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_));
    // A `?ptr<T>` parameter keeps its union, so address 0 is PHP null.
    let box_ty = ctx.local_mixed_box_type(slot)?;
    let sensitive = super::backtrace_sensitive::is_sensitive(ctx, name);
    if sensitive {
        super::backtrace_sensitive::wrap_value(ctx, &box_ty)?;
    } else if !borrowed_box {
        emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
    }
    append_box_to_saved_array(ctx, sensitive || !borrowed_box);
    Ok(())
}

/// Takes an owner of the collector in the integer result register, as a list the readers can index.
///
/// Only a collector of boxed values can be a hash; typed ones stay borrowed.
fn retain_argument_list(ctx: &mut FunctionContext<'_>, element_ty: &PhpType) {
    if matches!(element_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        abi::emit_call_label(ctx.emitter, "__rt_backtrace_arg_list");
    }
}

/// Pops the collector `retain_argument_list` prepared and drops the owner it took.
fn release_argument_list(ctx: &mut FunctionContext<'_>, element_ty: &PhpType) {
    abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    if matches!(element_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    }
}

/// Appends an indexed-array range into the boxed-Mixed destination saved on the stack.
fn append_argument_array_range(
    ctx: &mut FunctionContext<'_>,
    start: usize,
    element_ty: &PhpType,
    sensitive: bool,
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    retain_argument_list(ctx, element_ty);
    abi::emit_push_reg(ctx.emitter, &result_reg);
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    abi::emit_load_int_immediate(ctx.emitter, &result_reg, start as i64);
    abi::emit_store_to_sp(ctx.emitter, &result_reg, 0);
    let source_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, source_reg, 32);
    abi::emit_load_from_address(ctx.emitter, source_reg, source_reg, 0);
    abi::emit_store_to_sp(ctx.emitter, source_reg, 8);

    let loop_label = ctx.next_label("debug_backtrace_arg_tail");
    let done = ctx.next_label("debug_backtrace_arg_tail_done");
    ctx.emitter.label(&loop_label);
    emit_argument_tail_done_guard(ctx, &done);
    if sensitive {
        emit_load_argument_tail_value(ctx, &element_ty.codegen_repr());
        super::backtrace_sensitive::wrap_value(ctx, element_ty)?;
        append_argument_tail_box(ctx, true);
    } else {
        emit_append_argument_tail_value(ctx, element_ty);
    }
    increment_argument_tail_index(ctx);
    abi::emit_jump(ctx.emitter, &loop_label);
    ctx.emitter.label(&done);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    release_argument_list(ctx, element_ty);
    Ok(())
}

/// Branches after every requested hidden argument has been appended.
fn emit_argument_tail_done_guard(ctx: &mut FunctionContext<'_>, done: &str) {
    let index_reg = abi::int_result_reg(ctx.emitter);
    let length_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, index_reg, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length_reg, 8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter
                .instruction(&format!("cmp {index_reg}, {length_reg}"));
            ctx.emitter.instruction(&format!("b.ge {done}"));                   // stop after every hidden argument is appended
        }
        Arch::X86_64 => {
            ctx.emitter
                .instruction(&format!("cmp {index_reg}, {length_reg}"));
            ctx.emitter.instruction(&format!("jge {done}"));                    // stop after every hidden argument is appended
        }
    }
}

/// Boxes and appends the current indexed hidden argument according to its slot type.
fn emit_append_argument_tail_value(ctx: &mut FunctionContext<'_>, element_ty: &PhpType) {
    let repr = element_ty.codegen_repr();
    if matches!(repr, PhpType::Mixed | PhpType::Union(_)) {
        emit_append_borrowed_argument_tail_box(ctx);
        return;
    }

    emit_load_argument_tail_value(ctx, &repr);
    emit_box_current_value_as_mixed(ctx.emitter, &repr);
    append_argument_tail_box(ctx, true);
}

/// Appends one borrowed boxed-Mixed hidden argument without rebuilding its cell.
fn emit_append_borrowed_argument_tail_box(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 32);
            ctx.emitter.instruction("add x10, x10, #24");                       // advance from array metadata to Mixed slots
            ctx.emitter.instruction("ldr x1, [x10, x9, lsl #3]");               // load the borrowed boxed argument cell
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 48);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", 32);
            ctx.emitter.instruction("mov rsi, QWORD PTR [r11 + r10 * 8 + 24]"); // load the borrowed boxed argument cell
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 48);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 48);
}

/// Loads one typed hidden-argument array slot into the canonical result registers.
fn emit_load_argument_tail_value(ctx: &mut FunctionContext<'_>, element_ty: &PhpType) {
    let stride = element_ty.stack_size().max(8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 32);
            if stride == 16 {
                ctx.emitter.instruction("lsl x9, x9, #4");                      // scale the index for a two-word typed slot
                ctx.emitter.instruction("add x10, x10, x9");                    // select the indexed typed slot
                ctx.emitter.instruction("add x10, x10, #24");                   // advance past array metadata
            } else {
                ctx.emitter.instruction("add x10, x10, #24");                   // advance past array metadata
                ctx.emitter.instruction("add x10, x10, x9, lsl #3");            // select the indexed one-word slot
            }
            match element_ty {
                PhpType::Float => ctx.emitter.instruction("ldr d0, [x10]"),     // load a typed floating-point argument
                PhpType::Str => ctx.emitter.instruction("ldp x1, x2, [x10]"),   // load a typed string pointer and length
                PhpType::TaggedScalar => ctx.emitter.instruction("ldp x0, x1, [x10]"), // load a typed tagged-scalar pair
                _ => ctx.emitter.instruction("ldr x0, [x10]"),                  // load a one-word typed argument
            }
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", 32);
            if stride == 16 {
                ctx.emitter.instruction("shl r10, 4");                          // scale the index for a two-word typed slot
                ctx.emitter.instruction("lea r11, [r11 + r10 + 24]");           // select the indexed typed slot after metadata
            } else {
                ctx.emitter.instruction("lea r11, [r11 + r10 * 8 + 24]");       // select the indexed one-word slot after metadata
            }
            match element_ty {
                PhpType::Float => ctx.emitter.instruction("movsd xmm0, QWORD PTR [r11]"), // load a typed floating-point argument
                PhpType::Str => {
                    ctx.emitter.instruction("mov rax, QWORD PTR [r11]");        // load the typed string pointer
                    ctx.emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");    // load the typed string length
                }
                PhpType::TaggedScalar => {
                    ctx.emitter.instruction("mov rax, QWORD PTR [r11]");        // load the tagged-scalar payload
                    ctx.emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");    // load the tagged-scalar tag
                }
                _ => ctx.emitter.instruction("mov rax, QWORD PTR [r11]"),       // load a one-word typed argument
            }
        }
    }
}

/// Appends a boxed hidden argument and optionally releases the temporary cell afterward.
fn append_argument_tail_box(ctx: &mut FunctionContext<'_>, release_temporary: bool) {
    let box_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &box_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 64);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    abi::emit_store_to_sp(ctx.emitter, &box_reg, 64);
    if release_temporary {
        abi::emit_load_temporary_stack_slot(ctx.emitter, &box_reg, 0);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Advances the hidden-argument array index after one retained append.
fn increment_argument_tail_index(ctx: &mut FunctionContext<'_>) {
    let index_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, index_reg, 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("add x0, x0, #1"),             // advance the hidden-argument index
        Arch::X86_64 => ctx.emitter.instruction("add rax, 1"),                  // advance the hidden-argument index
    }
    abi::emit_store_to_sp(ctx.emitter, index_reg, 0);
}

/// Drops defaulted parameters beyond the actual caller-supplied argument count.
fn trim_argument_array_to_actual_count(ctx: &mut FunctionContext<'_>) {
    let no_trim = ctx.next_label("debug_backtrace_args_not_trimmed");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::secondary_scratch_reg(ctx.emitter),
        CALLBACK_ARG_COUNT_OFFSET + 16,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x10, #0");                             // test whether caller-count metadata is available
            ctx.emitter.instruction(&format!("b.lt {no_trim}"));                // keep every argument when the count is unknown
            ctx.emitter.instruction("mov x2, x10");                             // pass the caller-visible slice length
            ctx.emitter.instruction("mov x1, #0");                              // slice from the first argument
            ctx.emitter.instruction("mov x3, #1");                              // retain refcounted Mixed elements in the slice
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp r10, 0");                              // test whether caller-count metadata is available
            ctx.emitter.instruction(&format!("jl {no_trim}"));                  // keep every argument when the count is unknown
            ctx.emitter.instruction("mov rdx, r10");                            // pass the caller-visible slice length
            ctx.emitter.instruction("mov rdi, rax");                            // pass the original argument array
            ctx.emitter.instruction("xor esi, esi");                            // slice from the first argument
            ctx.emitter.instruction("mov ecx, 1");                              // retain refcounted Mixed elements in the slice
        }
    }
    let original = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &original);
    if ctx.emitter.target.arch == Arch::AArch64 {
        abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_slice_refcounted");
    let sliced = abi::int_result_reg(ctx.emitter).to_string();
    emit_array_value_type_stamp(ctx.emitter, &sliced, &PhpType::Mixed);
    abi::emit_push_reg(ctx.emitter, &sliced);
    abi::emit_load_temporary_stack_slot(ctx.emitter, &original, 16);
    abi::emit_call_label(ctx.emitter, "__rt_decref_array");
    abi::emit_pop_reg(ctx.emitter, &sliced);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    ctx.emitter.label(&no_trim);
}

/// Prints every selected AOT activation in PHP's numbered compact backtrace form.
pub(super) fn lower_debug_print_backtrace(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let options = expect_operand(inst, 0)?;
    let limit = expect_operand(inst, 1)?;
    let done = ctx.next_label("debug_print_backtrace_done");
    ctx.load_value_to_result(limit)?;
    emit_branch_if_negative(ctx, &done);
    abi::emit_reserve_temporary_stack(ctx.emitter, PRINT_TRACE_STATE_BYTES);
    ctx.load_value_to_result(options)?;
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_OPTIONS_OFFSET,
    );
    ctx.load_value_to_result(limit)?;
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_LIMIT_OFFSET,
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        TRACE_COUNT_OFFSET,
    );
    start_trace_cursor(ctx);

    let loop_label = ctx.next_label("debug_print_backtrace_walk");
    let next_label = ctx.next_label("debug_print_backtrace_next_frame");
    let finish_label = ctx.next_label("debug_print_backtrace_walk_done");
    ctx.emitter.label(&loop_label);
    emit_trace_limit_guard(ctx, &finish_label);
    let cursor_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, cursor_reg, TRACE_CURSOR_OFFSET);
    emit_branch_if_zero(ctx, cursor_reg, &finish_label);
    emit_skip_owned_guard(ctx, cursor_reg, &next_label);
    let callback_reg = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_from_address(ctx.emitter, callback_reg, cursor_reg, 24);
    emit_branch_if_zero(ctx, callback_reg, &next_label);
    emit_frame_printer_call(ctx, callback_reg);
    increment_trace_count(ctx);
    ctx.emitter.label(&next_label);
    advance_trace_cursor(ctx);
    abi::emit_jump(ctx.emitter, &loop_label);
    ctx.emitter.label(&finish_label);
    abi::emit_release_temporary_stack(ctx.emitter, PRINT_TRACE_STATE_BYTES);
    ctx.emitter.label(&done);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    Ok(())
}

/// Calls one activation's frame reader in print mode with its zero-based output index.
fn emit_frame_printer_call(ctx: &mut FunctionContext<'_>, callback_reg: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", TRACE_CURSOR_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", TRACE_OPTIONS_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x2", TRACE_COUNT_OFFSET);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", TRACE_CURSOR_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", TRACE_OPTIONS_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdx", TRACE_COUNT_OFFSET);
        }
    }
    abi::emit_call_reg(ctx.emitter, callback_reg);
}

/// Prints one suspended frame's metadata and live arguments from its reader callback.
fn emit_printed_frame(ctx: &mut FunctionContext<'_>) -> Result<()> {
    write_static_trace_bytes(ctx, "#");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_PRINT_INDEX_OFFSET,
    );
    abi::emit_write_stdout(ctx.emitter, &PhpType::Int);
    let from_engine = ctx.next_label("printed_frame_from_engine");
    let named = ctx.next_label("printed_frame_name");
    emit_branch_if_generated_line(ctx, CALLBACK_LINE_OFFSET, &from_engine);
    if ctx.module.source_files.len() <= 1 {
        let file = ctx.module.source_path.as_deref().unwrap_or("Unknown");
        write_static_trace_bytes(ctx, &format!(" {file}("));
    } else {
        write_static_trace_bytes(ctx, " ");
        load_callback_file(ctx, 0);
        abi::emit_write_stdout(ctx.emitter, &PhpType::Str);
        write_static_trace_bytes(ctx, "(");
    }
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_LINE_OFFSET,
    );
    abi::emit_write_stdout(ctx.emitter, &PhpType::Int);
    write_static_trace_bytes(ctx, ")");
    abi::emit_jump(ctx.emitter, &named);
    ctx.emitter.label(&from_engine);
    write_static_trace_bytes(ctx, " [internal function]");
    ctx.emitter.label(&named);
    write_static_trace_bytes(ctx, &format!(": {}(", display_function_name(ctx)));
    emit_printed_live_arguments(ctx)?;
    write_static_trace_bytes(ctx, ")\n");
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    Ok(())
}

/// Writes one compile-time byte string through the capture-aware stdout funnel.
fn write_static_trace_bytes(ctx: &mut FunctionContext<'_>, bytes: &str) {
    let (label, len) = ctx.data.add_string(bytes.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    abi::emit_write_stdout(ctx.emitter, &PhpType::Str);
}

/// Prints the value one parameter's slot holds, or PHP's rendering of a sensitive one.
fn print_live_argument(ctx: &mut FunctionContext<'_>, name: &str, slot: crate::ir::LocalSlotId) -> Result<()> {
    ctx.load_local_to_result(slot)?;
    // A `?ptr<T>` parameter keeps its union, so address 0 prints as PHP null.
    let ty = ctx.local_mixed_box_type(slot)?;
    if super::backtrace_sensitive::is_sensitive(ctx, name)
        && !super::backtrace_sensitive::wrapper_class_is_emitted(ctx)
    {
        // An uncaught-exception trace reaches every function's reader, including ones in
        // programs that never build the wrapper class: print PHP's rendering of it, never
        // the value itself.
        super::backtrace_sensitive::emit_printed_placeholder(ctx);
    } else if super::backtrace_sensitive::is_sensitive(ctx, name) {
        super::backtrace_sensitive::wrap_value(ctx, &ty)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    } else {
        print_current_argument_value(ctx, &ty);
    }
    Ok(())
}

/// Prints current source-visible parameters and collected surplus arguments.
fn emit_printed_live_arguments(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let skip = ctx.next_label("debug_print_backtrace_skip_args");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_OPTIONS_OFFSET,
    );
    emit_branch_if_bit_set(ctx, DEBUG_BACKTRACE_IGNORE_ARGS, &skip);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    abi::emit_store_to_sp(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_PRINT_ARG_COUNT_OFFSET,
    );

    let done = ctx.next_label("debug_print_backtrace_args_done");
    // Named arguments a variadic collected are listed even when fewer positional ones arrived.
    let fixed_done = ctx.next_label("debug_print_backtrace_fixed_args_done");
    let uncollected = ctx.next_label("debug_print_backtrace_uncollected_args");
    let signature = ctx.function.signature.clone();
    let source_variadic = signature
        .as_ref()
        .and_then(|signature| signature.variadic.clone())
        .filter(|name| name != crate::func_args::HIDDEN_ARGS_PARAM);
    let parameters = signature
        .as_ref()
        .map(|signature| {
            signature
                .params
                .iter()
                .filter(|(name, _)| {
                    name != crate::func_args::HIDDEN_ARGS_PARAM
                        && name != crate::func_args::HIDDEN_ARGC_PARAM
                        && source_variadic.as_deref() != Some(name.as_str())
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for (name, _) in parameters {
        emit_printed_actual_count_guard(ctx, 0, &fixed_done);
        emit_printed_argument_separator(ctx, 0);
        with_live_parameter_slot(ctx, &name, &mut |ctx, slot| print_live_argument(ctx, &name, slot))?;
        increment_printed_argument_count(ctx, 0);
    }
    ctx.emitter.label(&fixed_done);
    let collects_every_argument =
        ctx.local_slot_by_name(crate::func_args::HIDDEN_ARGS_PARAM).is_some();
    if !collects_every_argument {
        // The declared `...$rest` array still holds every surplus argument, and PHP lists them
        // one by one after the fixed parameters.
        emit_printed_variadic(ctx, source_variadic.as_deref(), false)?;
    }
    if let Some(hidden_args) = ctx.local_slot_by_name(crate::func_args::HIDDEN_ARGS_PARAM) {
        let hidden_ty = ctx.local_php_type(hidden_args)?;
        let element_ty = match hidden_ty {
            PhpType::Array(element_ty) => *element_ty,
            other => {
                return Err(crate::codegen::CodegenIrError::unsupported(format!(
                    "backtrace hidden argument collector PHP type {other:?}"
                )));
            }
        };
        ctx.load_local_to_result(hidden_args)?;
        // A parameter guard throws before the body collects its arguments: nothing is stored yet.
        emit_branch_if_zero(ctx, abi::int_result_reg(ctx.emitter), &uncollected);
        let starts_with_count = ctx
            .local_slot_by_name(crate::func_args::HIDDEN_ARGC_PARAM)
            .is_some()
            || signature
                .as_ref()
                .is_some_and(crate::func_args::sig_collects_optional_arg_count);
        emit_printed_argument_array_range(
            ctx,
            usize::from(starts_with_count),
            &element_ty,
            &done,
            source_variadic.as_ref().is_some_and(|name| super::backtrace_sensitive::is_sensitive(ctx, name)),
        )?;
    }
    ctx.emitter.label(&done);
    if collects_every_argument {
        emit_printed_variadic(ctx, source_variadic.as_deref(), true)?;
        abi::emit_jump(ctx.emitter, &skip);
        ctx.emitter.label(&uncollected);
        emit_printed_variadic(ctx, source_variadic.as_deref(), false)?;
    }
    ctx.emitter.label(&skip);
    Ok(())
}

/// Prints the arguments held by the declared variadic parameter `name`, if the function has one.
///
/// The array is packed or a hash depending on the call, so the runtime formatter walks it.
/// `named_only` skips the positional entries a hidden collector already listed.
fn emit_printed_variadic(
    ctx: &mut FunctionContext<'_>,
    name: Option<&str>,
    named_only: bool,
) -> Result<()> {
    let Some((name, slot)) = name.and_then(|name| Some((name, ctx.local_slot_by_name(name)?)))
    else {
        return Ok(());
    };
    let mut flags = 0;
    let scalar_tag = match ctx.local_php_type(slot)? {
        PhpType::Array(element) => match element.codegen_repr() {
            inline @ (PhpType::Float | PhpType::Bool | PhpType::False | PhpType::Void
            | PhpType::Resource(_)) => i64::from(crate::codegen::runtime_value_tag(&inline)),
            _ => 0,
        },
        // An `iterable` slot holds the bare heap pointer of either collection shape.
        PhpType::AssocArray { .. } | PhpType::Iterable => 0,
        PhpType::Mixed | PhpType::Union(_) => {
            flags |= VARIADIC_BOXED;
            0
        }
        _ => return Ok(()),
    };
    if super::backtrace_sensitive::is_sensitive(ctx, name) {
        flags |= VARIADIC_SENSITIVE;
    }
    if named_only {
        flags |= VARIADIC_NAMED_ONLY;
    }
    ctx.load_local_to_result(slot)?;
    let target = ctx.emitter.target;
    let array_reg = abi::int_arg_reg_name(target, 0);
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, array_reg, result_reg);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_arg_reg_name(target, 1),
        CALLBACK_PRINT_ARG_COUNT_OFFSET,
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), scalar_tag);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), flags);
    abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_variadic");
    abi::emit_store_to_sp(ctx.emitter, result_reg, CALLBACK_PRINT_ARG_COUNT_OFFSET);
    Ok(())
}

/// Stops argument printing after the number of values actually supplied by the caller.
fn emit_printed_actual_count_guard(
    ctx: &mut FunctionContext<'_>,
    stack_shift: usize,
    done: &str,
) {
    let unlimited = ctx.next_label("debug_print_backtrace_all_args");
    let actual_reg = abi::int_result_reg(ctx.emitter);
    let printed_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        actual_reg,
        CALLBACK_ARG_COUNT_OFFSET + stack_shift,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // test whether caller-count metadata is available
            ctx.emitter.instruction(&format!("b.lt {unlimited}"));              // print all arguments when the count is unknown
            abi::emit_load_temporary_stack_slot(
                ctx.emitter,
                printed_reg,
                CALLBACK_PRINT_ARG_COUNT_OFFSET + stack_shift,
            );
            ctx.emitter.instruction("cmp x10, x0");                             // compare printed arguments with the actual count
            ctx.emitter.instruction(&format!("b.ge {done}"));                   // stop before defaulted parameters
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // test whether caller-count metadata is available
            ctx.emitter.instruction(&format!("js {unlimited}"));                // print all arguments when the count is unknown
            abi::emit_load_temporary_stack_slot(
                ctx.emitter,
                printed_reg,
                CALLBACK_PRINT_ARG_COUNT_OFFSET + stack_shift,
            );
            ctx.emitter.instruction("cmp r10, rax");                            // compare printed arguments with the actual count
            ctx.emitter.instruction(&format!("jge {done}"));                    // stop before defaulted parameters
        }
    }
    ctx.emitter.label(&unlimited);
}

/// Writes the comma separator before every argument except the first.
fn emit_printed_argument_separator(ctx: &mut FunctionContext<'_>, stack_shift: usize) {
    let first = ctx.next_label("debug_print_backtrace_first_arg");
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        CALLBACK_PRINT_ARG_COUNT_OFFSET + stack_shift,
    );
    emit_branch_if_zero(ctx, abi::int_result_reg(ctx.emitter), &first);
    write_static_trace_bytes(ctx, ", ");
    ctx.emitter.label(&first);
}

/// Boxes and prints the current typed value while preserving borrowed ownership.
fn print_current_argument_value(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    let repr = ty.codegen_repr();
    let borrowed_box = matches!(repr, PhpType::Mixed | PhpType::Union(_));
    if !borrowed_box {
        emit_box_current_value_as_mixed(ctx.emitter, &crate::types::mixed_box_php_type(ty));
    }
    let box_reg = abi::int_result_reg(ctx.emitter).to_string();
    if !borrowed_box {
        abi::emit_push_reg(ctx.emitter, &box_reg);
    }
    abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
    if !borrowed_box {
        abi::emit_load_temporary_stack_slot(ctx.emitter, &box_reg, 0);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
        abi::emit_release_temporary_stack(ctx.emitter, 16);
    }
}

/// Increments the number of arguments already rendered for the active frame.
fn increment_printed_argument_count(ctx: &mut FunctionContext<'_>, stack_shift: usize) {
    let count_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(
        ctx.emitter,
        count_reg,
        CALLBACK_PRINT_ARG_COUNT_OFFSET + stack_shift,
    );
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("add x0, x0, #1"),             // count one rendered argument
        Arch::X86_64 => ctx.emitter.instruction("add rax, 1"),                  // count one rendered argument
    }
    abi::emit_store_to_sp(
        ctx.emitter,
        count_reg,
        CALLBACK_PRINT_ARG_COUNT_OFFSET + stack_shift,
    );
}

/// Prints a typed range from the hidden array that stores variadic and surplus arguments.
fn emit_printed_argument_array_range(
    ctx: &mut FunctionContext<'_>,
    start: usize,
    element_ty: &PhpType,
    all_done: &str,
    sensitive: bool,
) -> Result<()> {
    let source_reg = abi::int_result_reg(ctx.emitter).to_string();
    retain_argument_list(ctx, element_ty);
    abi::emit_push_reg(ctx.emitter, &source_reg);
    abi::emit_reserve_temporary_stack(ctx.emitter, 32);
    abi::emit_load_int_immediate(ctx.emitter, &source_reg, start as i64);
    abi::emit_store_to_sp(ctx.emitter, &source_reg, 0);
    let length_reg = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length_reg, 32);
    abi::emit_load_from_address(ctx.emitter, length_reg, length_reg, 0);
    abi::emit_store_to_sp(ctx.emitter, length_reg, 8);

    let loop_label = ctx.next_label("debug_print_backtrace_arg_tail");
    let range_done = ctx.next_label("debug_print_backtrace_arg_tail_done");
    ctx.emitter.label(&loop_label);
    emit_argument_tail_done_guard(ctx, &range_done);
    emit_printed_actual_count_guard(ctx, 48, &range_done);
    emit_printed_argument_separator(ctx, 48);
    let repr = element_ty.codegen_repr();
    if sensitive && !super::backtrace_sensitive::wrapper_class_is_emitted(ctx) {
        // See `emit_printed_live_arguments`: never the value, PHP's rendering of the wrapper.
        super::backtrace_sensitive::emit_printed_placeholder(ctx);
    } else if sensitive {
        emit_load_argument_tail_value(ctx, &repr);
        super::backtrace_sensitive::wrap_value(ctx, &repr)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
        abi::emit_pop_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    } else if matches!(repr, PhpType::Mixed | PhpType::Union(_)) {
        load_borrowed_argument_tail_box(ctx);
        abi::emit_call_label(ctx.emitter, "__rt_backtrace_print_arg");
    } else {
        emit_load_argument_tail_value(ctx, &repr);
        print_current_argument_value(ctx, &repr);
    }
    increment_printed_argument_count(ctx, 48);
    increment_argument_tail_index(ctx);
    abi::emit_jump(ctx.emitter, &loop_label);
    ctx.emitter.label(&range_done);
    abi::emit_release_temporary_stack(ctx.emitter, 32);
    release_argument_list(ctx, element_ty);
    emit_printed_actual_count_guard(ctx, 0, all_done);
    Ok(())
}

/// Loads one borrowed boxed-Mixed value from the current hidden-argument array slot.
fn load_borrowed_argument_tail_box(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x9", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 32);
            ctx.emitter.instruction("add x10, x10, #24");                       // advance from array metadata to Mixed slots
            ctx.emitter.instruction("ldr x0, [x10, x9, lsl #3]");               // load the borrowed boxed argument for printing
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 0);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r11", 32);
            ctx.emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8 + 24]"); // load the borrowed boxed argument for printing
        }
    }
}

/// Returns the name PHP gives the hook compiled into the accessor `method`: `$name::get`.
fn property_hook_label(method: &str) -> Option<String> {
    method
        .strip_prefix("__propget_")
        .map(|property| format!("${property}::get"))
        .or_else(|| method.strip_prefix("__propset_").map(|property| format!("${property}::set")))
}

/// Returns class, function, and call-type strings for the current frame.
fn frame_function_parts(ctx: &FunctionContext<'_>) -> (Option<String>, String, &'static str) {
    if let Some(label) = &ctx.function.display_name {
        // A closure declared in a class keeps that class and the call type PHP prints for it:
        // `Class->{closure:...}()` when `$this` is bound, `Class::{closure:...}()` otherwise.
        let class = ctx
            .function
            .lexical_class
            .as_ref()
            .map(|class| class.trim_start_matches('\\').to_string());
        let call_type = if class.is_none() {
            ""
        } else if ctx.function.flags.binds_receiver || ctx.local_slot_by_name("this").is_some() {
            "->"
        } else {
            "::"
        };
        return (class, label.clone(), call_type);
    }
    match ctx.function.display_name().rsplit_once("::") {
        Some((class, function)) => (
            Some(class.trim_start_matches('\\').to_string()),
            property_hook_label(function).unwrap_or_else(|| function.to_string()),
            if ctx.function.flags.is_static { "::" } else { "->" },
        ),
        None => (
            None,
            ctx.function.display_name().trim_start_matches('\\').to_string(),
            "",
        ),
    }
}

/// Returns the compact callable spelling used by `debug_print_backtrace()`.
fn display_function_name(ctx: &FunctionContext<'_>) -> String {
    let (class, function, call_type) = frame_function_parts(ctx);
    class.map_or(function.clone(), |class| format!("{class}{call_type}{function}"))
}

/// Allocates an indexed array whose elements are boxed Mixed cells.
fn allocate_mixed_array(ctx: &mut FunctionContext<'_>, capacity: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", 8);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", 8);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_new");
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    emit_array_value_type_stamp(ctx.emitter, &result_reg, &PhpType::Mixed);
}

/// Allocates an empty string-keyed hash holding boxed Mixed cells.
fn allocate_mixed_hash(ctx: &mut FunctionContext<'_>, capacity: usize) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x0", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x1", 7);
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "rdi", capacity.max(1) as i64);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", 7);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_new");
}

/// Inserts one static string as a boxed value into the saved frame hash.
fn insert_boxed_string(ctx: &mut FunctionContext<'_>, key: &str, value: &str) {
    let (label, len) = ctx.data.add_string(value.as_bytes());
    let (ptr_reg, len_reg) = abi::string_result_regs(ctx.emitter);
    abi::emit_symbol_address(ctx.emitter, ptr_reg, &label);
    abi::emit_load_int_immediate(ctx.emitter, len_reg, len as i64);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    insert_current_boxed_hash_value(ctx, key);
}

/// Transfers the current boxed value into the hash pointer saved at the stack top.
fn insert_current_boxed_hash_value(ctx: &mut FunctionContext<'_>, key: &str) {
    let (key_label, key_len) = ctx.data.add_string(key.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x3, x0");                              // pass the boxed hash value
            ctx.emitter.instruction("mov x4, xzr");                             // string keys have no high payload word
            abi::emit_pop_reg(ctx.emitter, "x0");
            abi::emit_symbol_address(ctx.emitter, "x1", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "x2", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "x5", 7);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rcx, rax");                            // pass the boxed hash value
            ctx.emitter.instruction("xor r8, r8");                              // string keys have no high payload word
            abi::emit_pop_reg(ctx.emitter, "rdi");
            abi::emit_symbol_address(ctx.emitter, "rsi", &key_label);
            abi::emit_load_int_immediate(ctx.emitter, "rdx", key_len as i64);
            abi::emit_load_int_immediate(ctx.emitter, "r9", 7);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_hash_set");
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
}

/// Appends the current boxed cell to the saved array and optionally drops its temporary owner.
fn append_box_to_saved_array(ctx: &mut FunctionContext<'_>, release_temporary: bool) {
    let result_reg = abi::int_result_reg(ctx.emitter).to_string();
    abi::emit_push_reg(ctx.emitter, &result_reg);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x1", 0);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 16);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rsi", 0);
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_array_push_refcounted");
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction("str x0, [sp, #16]"),          // update the saved array after append
        Arch::X86_64 => ctx.emitter.instruction("mov QWORD PTR [rsp + 16], rax"), // update the saved array after append
    }
    if release_temporary {
        abi::emit_load_temporary_stack_slot(ctx.emitter, &result_reg, 0);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    }
    abi::emit_release_temporary_stack(ctx.emitter, 16);
}

/// Emits an empty indexed Mixed array.
fn emit_empty_trace(ctx: &mut FunctionContext<'_>) -> Result<()> {
    allocate_mixed_array(ctx, 0);
    Ok(())
}

/// Branches to `label` when the current signed integer result is negative.
fn emit_branch_if_negative(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare the signed result with zero
            ctx.emitter.instruction(&format!("b.lt {label}"));                  // branch when the result is negative
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // set flags from the signed result
            ctx.emitter.instruction(&format!("js {label}"));                    // branch when the result is negative
        }
    }
}

/// Branches to `label` when the requested register contains zero.
fn emit_branch_if_zero(ctx: &mut FunctionContext<'_>, reg: &str, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("cbz {reg}, {label}")), // branch when the selected register is null
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {reg}, {reg}"));             // set flags from the selected register
            ctx.emitter.instruction(&format!("jz {label}"));                    // branch when the selected register is null
        }
    }
}

/// Branches to `label` when one bit is set in the current integer result.
fn emit_branch_if_bit_set(ctx: &mut FunctionContext<'_>, bit: i64, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("tst x0, #{bit}"));                // test the requested option bit
            ctx.emitter.instruction(&format!("b.ne {label}"));                  // branch when the option bit is set
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test rax, {bit}"));               // test the requested option bit
            ctx.emitter.instruction(&format!("jnz {label}"));                   // branch when the option bit is set
        }
    }
}
