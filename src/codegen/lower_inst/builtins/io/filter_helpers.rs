//! Purpose:
//! Filter ids, params, user filters, and boxed stream resources.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;
use crate::codegen_support::fd_tables::{self, FdTable};

use crate::ir::STREAM_FILTER_PARAM_UNSET;

/// Shared builtin filter names and byte-table ids for literal and dynamic dispatch.
pub(super) const BUILTIN_STREAM_FILTERS: &[(&str, u8)] = &[
    ("string.toupper", 1),
    ("string.tolower", 2),
    ("string.rot13", 3),
    ("string.strip_tags", 4),
    ("dechunk", 5),
    ("convert.base64-encode", 6),
    ("convert.base64-decode", 7),
    ("convert.quoted-printable-encode", 8),
    ("convert.quoted-printable-decode", 9),
];

/// Maps runtime-supported built-in stream filter names to byte-table ids.
pub(super) fn stream_filter_id(name: &str) -> Option<u8> {
    BUILTIN_STREAM_FILTERS.iter().find_map(|(candidate, id)| (*candidate == name).then_some(*id))
}

/// Returns how many PHP arguments the call supplied, excluding the four
/// lowering-owned parameter operands (`level`, `blocks`, `work`, `write_seek_mode`)
/// that `stream_filter_append()`/`prepend()` carry after the visible arguments.
///
/// A call without those four operands has at most four visible arguments, so a
/// length of six or more always means they are present.
pub(super) fn stream_filter_argument_count(inst: &Instruction) -> usize {
    if inst.operands.len() >= 6 {
        inst.operands.len() - 4
    } else {
        inst.operands.len()
    }
}

/// Reads a compile-time integer filter parameter.
///
/// `$params` is PHP's fourth argument: either a bare int (the compression level or
/// block size) or an associative array whose `level`/`blocks`/`work` keys are
/// projected into the lowering-owned trailing operands. `key` selects which trailing
/// operand to read.
pub(super) fn const_int_filter_param(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    key: &str,
    primary: bool,
    min: i64,
    max: i64,
) -> Result<Option<i64>> {
    if inst.operands.len() >= 6 {
        let base = inst.operands.len() - 4;
        let slot = match key {
            "level" => Some(0),
            "blocks" => Some(1),
            "work" => Some(2),
            _ => None,
        };
        if let Some(slot) = slot {
            if let Some(number) = optional_const_i64_operand(ctx, inst.operands[base + slot])? {
                if number != STREAM_FILTER_PARAM_UNSET {
                    return Ok(Some(number.clamp(min, max)));
                }
            }
        }
    }
    if !primary || stream_filter_argument_count(inst) < 4 {
        return Ok(None);
    }
    let value = inst.operands[3];
    Ok(optional_const_i64_operand(ctx, value)?.map(|n| n.clamp(min, max)))
}

/// Returns the projected `write_seek_mode` code: 0 = preserve/absent, 1 = reset,
/// 2 = strict, 3 = statically invalid.
pub(super) fn stream_filter_seek_mode(ctx: &FunctionContext<'_>, inst: &Instruction) -> Result<i64> {
    if inst.operands.len() < 6 {
        return Ok(0);
    }
    let slot = inst.operands.len() - 1;
    Ok(optional_const_i64_operand(ctx, inst.operands[slot])?.unwrap_or(0))
}

/// Returns a literal integer operand when the value was produced by `ConstI64`.
pub(super) fn optional_const_i64_operand(ctx: &FunctionContext<'_>, value: ValueId) -> Result<Option<i64>> {
    let value_ref = ctx
        .function
        .value(value)
        .ok_or_else(|| CodegenIrError::missing_entry("value", value.as_raw()))?;
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let inst_ref = ctx
        .function
        .instruction(inst)
        .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst.as_raw()))?;
    if inst_ref.op != Op::ConstI64 {
        return Ok(None);
    }
    match inst_ref.immediate {
        Some(Immediate::I64(value)) => Ok(Some(value)),
        _ => Err(CodegenIrError::invalid_module(
            "integer literal operand has no i64 immediate",
        )),
    }
}

/// Attaches a built-in stream filter by appending or prepending its id to the
/// per-fd direction chain.
pub(super) fn lower_builtin_stream_filter_attach(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    id: u8,
    prepend: bool,
) -> Result<()> {
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "stream_filter_append")?;
    finish_builtin_stream_filter_attach(ctx, inst, id, prepend)
}

/// Attaches a builtin filter after validating its descriptor into the integer result register.
pub(super) fn finish_builtin_stream_filter_attach(
    ctx: &mut FunctionContext<'_>, inst: &Instruction, id: u8, prepend: bool,
) -> Result<()> {
    let skip_read = ctx.next_label("sf_skip_read");
    let skip_write = ctx.next_label("sf_skip_write");
    let refuse = ctx.next_label("sf_refuse_synthetic");
    let done = ctx.next_label("sf_attach_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 0);
    materialize_stream_filter_mode(ctx, inst)?;
    abi::emit_store_to_sp(ctx.emitter, abi::int_result_reg(ctx.emitter), 8);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
            ctx.emitter.instruction(&format!("mov x9, #{}", fd_tables::MAX_FD)); // first synthetic (wrapper) descriptor number
            ctx.emitter.instruction("cmp x0, x9");                              // negative or synthetic descriptor (unsigned compare)?
            ctx.emitter.instruction(&format!("b.hs {}", refuse));               // refuse instead of silently dropping the filter
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 8);
            ctx.emitter.instruction("tst x10, #1");                             // test whether STREAM_FILTER_READ is enabled
            ctx.emitter.instruction(&format!("b.eq {}", skip_read));            // skip the read chain when the read bit is clear
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
            ctx.emitter.instruction("mov x1, #0");                              // direction = 0 (read)
            ctx.emitter.instruction(&format!("mov x2, #{}", id));               // materialize the built-in stream-filter id
            ctx.emitter.instruction(&format!("mov x3, #{}", prepend as u8));    // prepend flag
            abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
            ctx.emitter.label(&skip_read);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x10", 8);
            ctx.emitter.instruction("tst x10, #2");                             // test whether STREAM_FILTER_WRITE is enabled
            ctx.emitter.instruction(&format!("b.eq {}", skip_write));           // skip the write chain when the write bit is clear
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
            ctx.emitter.instruction("mov x1, #1");                              // direction = 1 (write)
            ctx.emitter.instruction(&format!("mov x2, #{}", id));               // materialize the built-in stream-filter id
            ctx.emitter.instruction(&format!("mov x3, #{}", prepend as u8));    // prepend flag
            abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
            ctx.emitter.label(&skip_write);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
        }
        Arch::X86_64 => {
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            ctx.emitter.instruction(&format!("cmp rdi, {}", fd_tables::MAX_FD)); // negative or synthetic descriptor (unsigned compare)?
            ctx.emitter.instruction(&format!("jae {}", refuse));                // refuse instead of silently dropping the filters
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 8);
            ctx.emitter.instruction("test r10, 1");                             // test whether STREAM_FILTER_READ is enabled
            ctx.emitter.instruction(&format!("jz {}", skip_read));              // skip the read chain when the read bit is clear
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            ctx.emitter.instruction("xor esi, esi");                            // direction = 0 (read)
            ctx.emitter.instruction(&format!("mov edx, {}", id));               // materialize the built-in stream-filter id
            ctx.emitter.instruction(&format!("mov ecx, {}", prepend as u8));    // prepend flag
            abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
            ctx.emitter.label(&skip_read);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "r10", 8);
            ctx.emitter.instruction("test r10, 2");                             // test whether STREAM_FILTER_WRITE is enabled
            ctx.emitter.instruction(&format!("jz {}", skip_write));             // skip the write chain when the write bit is clear
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rdi", 0);
            ctx.emitter.instruction("mov esi, 1");                              // direction = 1 (write)
            ctx.emitter.instruction(&format!("mov edx, {}", id));               // materialize the built-in stream-filter id
            ctx.emitter.instruction(&format!("mov ecx, {}", prepend as u8));    // prepend flag
            abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
            ctx.emitter.label(&skip_write);
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 0);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
        }
    }
    if stream_filter_write_direction_enabled(ctx, inst)? {
        // The chain-add call above already recorded the write filter; the seek-mode metadata is
        // per-fd and shares the same bounded descriptor range.
        let mode = stream_filter_seek_mode(ctx, inst)?;
        store_stream_filter_write_seek_mode(
            ctx,
            abi::int_result_reg(ctx.emitter),
            mode,
            stream_filter_seek_label(id),
        );
    }
    // string.strip_tags / dechunk / convert.* are start-only on the read chain.
    if stream_filter_read_direction_enabled(ctx, inst)? && matches!(id, 4..=9) {
        store_stream_filter_read_seek_mode(
            ctx,
            abi::int_result_reg(ctx.emitter),
            1,
            stream_filter_seek_label(id),
        );
    }
    emit_boxed_stream_resource(ctx);
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&refuse);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    emit_boxed_bool(ctx, false);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Materializes the stream-filter mode operand, defaulting to STREAM_FILTER_ALL.
pub(super) fn materialize_stream_filter_mode(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if stream_filter_argument_count(inst) >= 3 {
        let mode = expect_operand(inst, 2)?;
        require_int_or_bool(
            ctx.load_value_to_result(mode)?.codegen_repr(),
            "stream_filter_append mode",
        )?;
        return Ok(());
    }
    emit_fd_result(ctx, 3);
    Ok(())
}

/// Materializes the optional stream-filter params operand as an owned boxed
/// Mixed cell, defaulting to PHP null when the caller omitted it.
pub(super) fn materialize_stream_filter_params(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    if stream_filter_argument_count(inst) < 4 {
        emit_null_mixed(ctx);
        return Ok(());
    }
    let params = expect_operand(inst, 3)?;
    let params_ty = ctx.value_php_type(params)?.codegen_repr();
    ctx.load_value_to_result(params)?;
    if matches!(params_ty, PhpType::Mixed | PhpType::Union(_)) {
        // The native filter owns a separate lease, including when the source is an
        // owning temporary. EIR retires the original argument after the fresh result,
        // or through its exception guard when onCreate throws.
        abi::emit_incref_if_refcounted(ctx.emitter, &params_ty);
    } else {
        emit_box_current_value_as_mixed(ctx.emitter, &params_ty);
    }
    Ok(())
}

/// Emits one `<function>(): <message>` warning through the shared diagnostic channel.
pub(super) fn emit_function_warning(
    ctx: &mut FunctionContext<'_>,
    function: &str,
    message: &str,
) {
    abi::emit_symbol_address(ctx.emitter, if ctx.emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" }, "_rt_warning_prefix");
    abi::emit_load_int_immediate(
        ctx.emitter,
        if ctx.emitter.target.arch == Arch::AArch64 { "x2" } else { "rsi" },
        "Warning: ".len() as i64,
    );
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    for text in [function, "(): ", message] {
        let (label, length) = ctx.data.add_string(text.as_bytes());
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_symbol_address(ctx.emitter, "x1", &label);
                abi::emit_load_int_immediate(ctx.emitter, "x2", length as i64);
            }
            Arch::X86_64 => {
                abi::emit_symbol_address(ctx.emitter, "rdi", &label);
                abi::emit_load_int_immediate(ctx.emitter, "rsi", length as i64);
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_diag_warning_fragment");
    }
    // The handler receives the message without the producer's display newline: the
    // shared dispatcher uses this length (full buffer minus the terminator) when it
    // builds `$message`, and still emits the complete line for default display.
    let handler_message_len =
        "Warning: ".len() + function.len() + "(): ".len() + message.len();
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        handler_message_len as i64,
    );
    abi::emit_store_reg_to_symbol(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        "_rt_diag_warning_message_len",
        0,
    );
    // The completing entry appends the final fragment: pass the newline here instead of
    // a separate `_fragment` call, which would append it twice.
    abi::emit_symbol_address(
        ctx.emitter,
        if ctx.emitter.target.arch == Arch::AArch64 { "x1" } else { "rdi" },
        "_rt_diag_newline",
    );
    abi::emit_load_int_immediate(
        ctx.emitter,
        if ctx.emitter.target.arch == Arch::AArch64 { "x2" } else { "rsi" },
        1,
    );
    abi::emit_call_label(ctx.emitter, "__rt_diag_warning");
}

/// Emits one `stream_filter_append(): <message>` warning.
fn emit_stream_filter_warning(ctx: &mut FunctionContext<'_>, message: &str) {
    emit_function_warning(ctx, "stream_filter_append", message);
}

/// Emits php-src's two warnings for a filter rejected by its `$params` and boxes
/// PHP false as the call result.
pub(super) fn emit_rejected_stream_filter(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
) -> Result<()> {
    emit_stream_filter_warning(
        ctx,
        "\"write_seek_mode\" filter parameter must be one of \"preserve\", \"reset\", or \"strict\"",
    );
    emit_stream_filter_warning(ctx, &format!("Unable to create or locate filter \"{name}\""));
    emit_boxed_bool(ctx, false);
    store_if_result(ctx, inst)
}

/// Records a filter direction's seekability mode and php-src filter label for the
/// descriptor in `fd_reg`, so `fseek()` can apply the mode's rule.
fn store_stream_filter_seek_mode(
    ctx: &mut FunctionContext<'_>,
    fd_reg: &str,
    mode: i64,
    label: &str,
    read: bool,
) {
    let (label_symbol, label_len) = ctx.data.add_string(label.as_bytes());
    let modes = if read { FdTable::ReadSeekModes } else { FdTable::WriteSeekModes };
    let ptrs = if read { FdTable::ReadSeekLabelPtrs } else { FdTable::WriteSeekLabelPtrs };
    let lens = if read { FdTable::ReadSeekLabelLens } else { FdTable::WriteSeekLabelLens };
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, modes, fd_reg, "x9");
            ctx.emitter.instruction(&format!("mov w10, #{}", mode));            // materialize the seek mode code
            ctx.emitter.instruction("strb w10, [x9]");                          // record the mode for this descriptor
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, ptrs, fd_reg, "x9");
            abi::emit_symbol_address(ctx.emitter, "x10", &label_symbol);
            ctx.emitter.instruction("str x10, [x9]");                           // record the php-src filter label pointer
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, lens, fd_reg, "x9");
            abi::emit_load_int_immediate(ctx.emitter, "x10", label_len as i64);
            ctx.emitter.instruction("str x10, [x9]");                           // record the php-src filter label length
        }
        Arch::X86_64 => {
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, modes, fd_reg, "r9");
            ctx.emitter.instruction(&format!("mov BYTE PTR [r9], {}", mode));  // record the mode for this descriptor
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, ptrs, fd_reg, "r9");
            abi::emit_symbol_address(ctx.emitter, "r10", &label_symbol);
            ctx.emitter.instruction("mov QWORD PTR [r9], r10");                // record the php-src filter label pointer
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, lens, fd_reg, "r9");
            abi::emit_load_int_immediate(ctx.emitter, "x10", label_len as i64);
            ctx.emitter.instruction("mov QWORD PTR [r9], r10");                // record the php-src filter label length
        }
    }
}

/// Records a write-direction filter's PHP 8.6 `write_seek_mode` and php-src label.
pub(super) fn store_stream_filter_write_seek_mode(
    ctx: &mut FunctionContext<'_>, fd_reg: &str, mode: i64, label: &str,
) {
    store_stream_filter_seek_mode(ctx, fd_reg, mode, label, false);
}

/// Records a read-direction filter's fixed seekability (start-only for the compression,
/// convert and iconv filters) and php-src label.
pub(super) fn store_stream_filter_read_seek_mode(
    ctx: &mut FunctionContext<'_>, fd_reg: &str, mode: i64, label: &str,
) {
    store_stream_filter_seek_mode(ctx, fd_reg, mode, label, true);
}

/// Returns whether a statically-known `$mode` enables the read direction.
pub(super) fn stream_filter_read_direction_enabled(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<bool> {
    if stream_filter_argument_count(inst) < 3 {
        return Ok(true);
    }
    match optional_const_i64_operand(ctx, inst.operands[2])? {
        Some(mode) => Ok(mode & 1 != 0),
        None => Ok(false),
    }
}

/// Returns php-src's filter label for the fseek diagnostic of a builtin filter id.
pub(super) fn stream_filter_seek_label(id: u8) -> &'static str {
    match id {
        // The convert.* factories publish one shared `convert.*` label.
        6..=9 => "convert.*",
        _ => BUILTIN_STREAM_FILTERS
            .iter()
            .find_map(|(name, candidate)| (*candidate == id).then_some(*name))
            .unwrap_or("stream filter"),
    }
}

/// Returns whether a statically-known `$mode` enables the write direction.
///
/// A dynamic mode cannot be reflected in the per-descriptor seek table at lowering time;
/// the write-seek rule is then left unregistered instead of guessed.
pub(super) fn stream_filter_write_direction_enabled(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
) -> Result<bool> {
    if stream_filter_argument_count(inst) < 3 {
        return Ok(true);
    }
    match optional_const_i64_operand(ctx, inst.operands[2])? {
        Some(mode) => Ok(mode & 2 != 0),
        None => Ok(false),
    }
}

/// Attaches a user-defined stream filter through the runtime registry.
pub(super) fn lower_user_stream_filter_attach(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let stream = expect_operand(inst, 0)?;
    let filter = expect_operand(inst, 1)?;
    load_stream_fd_to_result(ctx, stream, "stream_filter_append")?;
    abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    load_string_to_result(ctx, filter, "stream_filter_append filter")?;
    finish_user_stream_filter_attach(ctx, inst)
}

/// Attaches a userspace filter with its descriptor on the stack and name in result registers.
pub(super) fn finish_user_stream_filter_attach(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            materialize_stream_filter_mode(ctx, inst)?;
            abi::emit_push_reg(ctx.emitter, "x0");
            materialize_stream_filter_params(ctx, inst)?;
            ctx.emitter.instruction("mov x4, x0");                              // pass the boxed stream-filter params to the attach helper
            abi::emit_pop_reg(ctx.emitter, "x3");
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
            ctx.emitter.instruction("ldr x0, [sp]");                            // pass the saved stream descriptor without popping it yet
        }
        Arch::X86_64 => {
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            materialize_stream_filter_mode(ctx, inst)?;
            abi::emit_push_reg(ctx.emitter, "rax");
            materialize_stream_filter_params(ctx, inst)?;
            ctx.emitter.instruction("mov r8, rax");                             // pass the boxed stream-filter params to the attach helper
            abi::emit_pop_reg(ctx.emitter, "rcx");
            abi::emit_pop_reg_pair(ctx.emitter, "rsi", "rdx");
            ctx.emitter.instruction("mov rdi, QWORD PTR [rsp]");                // pass the saved stream descriptor without popping it yet
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_filter_attach_user");
    let fail = ctx.next_label("sfau_false");
    let done = ctx.next_label("sfau_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {}", fail));              // unknown filter or failed onCreate returns PHP false
            ctx.emitter.instruction("ldr x0, [sp]");                            // reload the descriptor for the returned filter resource
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_boxed_stream_resource(ctx);
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the PHP false boxing path
            ctx.emitter.label(&fail);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_boxed_bool(ctx, false);
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // did the attach helper report success?
            ctx.emitter.instruction(&format!("jz {}", fail));                   // unknown filter or failed onCreate returns PHP false
            ctx.emitter.instruction("mov rax, QWORD PTR [rsp]");                // reload the descriptor for the returned filter resource
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_boxed_stream_resource(ctx);
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the PHP false boxing path
            ctx.emitter.label(&fail);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            emit_boxed_bool(ctx, false);
            ctx.emitter.label(&done);
        }
    }
    store_if_result(ctx, inst)
}

/// Boxes the current integer result as a PHP stream-filter resource Mixed cell.
///
/// Mints a fresh resource id first: like a descriptor, a filter handle can repeat a
/// number a previous, now-released filter used, and PHP never hands the same
/// resource id out twice.
pub(super) fn emit_boxed_stream_resource(ctx: &mut FunctionContext<'_>) {
    abi::emit_call_label(ctx.emitter, "__rt_resource_id_mint");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x1, x0");                              // use the descriptor as the resource payload
            ctx.emitter.instruction("mov x2, #9");                              // resource subtype 9 identifies a stream filter
            ctx.emitter.instruction("mov x0, #9");                              // runtime tag 9 = resource
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // use the descriptor as the resource payload
            ctx.emitter.instruction("mov esi, 9");                              // resource subtype 9 identifies a stream filter
            ctx.emitter.instruction("mov eax, 9");                              // runtime tag 9 = resource
            abi::emit_call_label(ctx.emitter, "__rt_mixed_from_value");
        }
    }
}

/// Boxes a PHP boolean Mixed cell in the current result register.
pub(super) fn emit_boxed_bool(ctx: &mut FunctionContext<'_>, value: bool) {
    emit_bool_result(ctx, value);
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
}

/// Boxes a PHP null Mixed cell in the current result register.
pub(super) fn emit_null_mixed(ctx: &mut FunctionContext<'_>) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, #0");                              // null has no payload
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor eax, eax");                            // null has no payload
        }
    }
    emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Void);
}
