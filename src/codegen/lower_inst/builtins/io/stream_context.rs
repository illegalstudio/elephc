//! Purpose:
//! Stream wrapper registration, context state, and stream content reads.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

use crate::ir::ResourceCleanupKind;

/// Lowers `stream_wrapper_register(protocol, class, flags?)`.
pub(crate) fn lower_stream_wrapper_register(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_wrapper_register", 2, 3)?;
    let protocol = expect_operand(inst, 0)?;
    let class = expect_operand(inst, 1)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_to_result(ctx, protocol, "stream_wrapper_register protocol")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, class, "stream_wrapper_register class")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            abi::emit_pop_reg_pair(ctx.emitter, "x2", "x3");
            abi::emit_pop_reg_pair(ctx.emitter, "x0", "x1");
        }
        Arch::X86_64 => {
            load_string_to_result(ctx, protocol, "stream_wrapper_register protocol")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, class, "stream_wrapper_register class")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            abi::emit_pop_reg_pair(ctx.emitter, "rdx", "rcx");
            abi::emit_pop_reg_pair(ctx.emitter, "rdi", "rsi");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_register");
    store_if_result(ctx, inst)
}

/// Lowers `stream_wrapper_unregister(protocol)`.
pub(crate) fn lower_stream_wrapper_unregister(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_wrapper_unregister", 1)?;
    let protocol = expect_operand(inst, 0)?;
    load_string_to_result(ctx, protocol, "stream_wrapper_unregister protocol")?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x0, x1");                              // pass the protocol pointer as the first runtime argument
            ctx.emitter.instruction("mov x1, x2");                              // pass the protocol byte length as the second runtime argument
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov rdi, rax");                            // pass the protocol pointer as the first runtime argument
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the protocol byte length as the second runtime argument
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_stream_wrapper_unregister");
    store_if_result(ctx, inst)
}

/// Lowers `stream_wrapper_restore(protocol)` as a successful no-op.
pub(crate) fn lower_stream_wrapper_restore(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_wrapper_restore", 1)?;
    let protocol = expect_operand(inst, 0)?;
    load_string_to_result(ctx, protocol, "stream_wrapper_restore protocol")?;
    emit_bool_result(ctx, true);
    store_if_result(ctx, inst)
}

/// Register the swap routine reads its payload from (`x9` / `r11`).
fn swap_payload_reg(ctx: &FunctionContext<'_>) -> &'static str {
    match ctx.emitter.target.arch {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r11",
    }
}

/// Exchanges the context held in the integer result register with the active one.
///
/// `__rt_stream_context_swap` only touches the two active slots and its own scratch registers, so
/// every result register survives the call, and a second call with the same payload undoes the
/// first. A payload that is not a record address (the default context, a descriptor) is ignored.
pub(crate) fn emit_context_swap_current(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    let payload = swap_payload_reg(ctx);
    abi::emit_reg_move(ctx.emitter, payload, result);
    abi::emit_call_label(ctx.emitter, "__rt_stream_context_swap");
}

/// Loads the record payload of a context operand into the integer result register.
///
/// Returns `false`, and emits nothing, when the operand cannot hold a user context: only a boxed
/// value can, because every `stream_context_create()` result is a Mixed resource cell. A boxed
/// value that is not a kind-10 resource (null, `false`, a plain stream) yields payload 0, which
/// the swap ignores, so the default context stays active exactly as php falls back to it.
pub(crate) fn emit_context_payload_to_result(
    ctx: &mut FunctionContext<'_>,
    operand: ValueId,
) -> Result<bool> {
    if matches!(ctx.raw_value_php_type(operand)?, PhpType::Resource(_)) {
        // An unboxed resource is a bare descriptor (or the default context's reserved payload):
        // the per-stream table answers with the record it was opened with, 0 otherwise.
        ctx.load_value_to_result(operand)?;
        abi::emit_call_label(ctx.emitter, "__rt_stream_fd_context_get");
        return Ok(true);
    }
    if !matches!(
        ctx.raw_value_php_type(operand)?,
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return Ok(false);
    }
    ctx.load_value_to_result(operand)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    let zero = ctx.next_label("scx_zero");
    let stream = ctx.next_label("scx_stream");
    let done = ctx.next_label("scx_done");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #9");                              // only a resource cell can carry a context
            ctx.emitter.instruction(&format!("b.ne {}", zero));                 // anything else selects the default context
            ctx.emitter.instruction("cmp x2, #10");                             // kind 10 marks a stream context
            ctx.emitter.instruction(&format!("b.ne {}", stream));               // a stream answers with the context it was opened with
            ctx.emitter.instruction("mov x0, x1");                              // the record address is the resource payload
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the default-context fallback
            ctx.emitter.label(&stream);
            ctx.emitter.instruction("cmp x2, #1");                              // kind 1 marks a plain stream descriptor
            ctx.emitter.instruction(&format!("b.ne {}", zero));                 // other resources select the default context
            ctx.emitter.instruction("mov x0, x1");                              // the descriptor indexes the per-stream context table
            abi::emit_call_label(ctx.emitter, "__rt_stream_fd_context_get");
            ctx.emitter.instruction(&format!("b {}", done));                    // the recorded record, or 0 for the default context
            ctx.emitter.label(&zero);
            ctx.emitter.instruction("mov x0, #0");                              // payload 0 leaves the active context alone
            ctx.emitter.label(&done);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 9");                              // only a resource cell can carry a context
            ctx.emitter.instruction(&format!("jne {}", zero));                  // anything else selects the default context
            ctx.emitter.instruction("cmp rdx, 10");                             // kind 10 marks a stream context
            ctx.emitter.instruction(&format!("jne {}", stream));                // a stream answers with the context it was opened with
            ctx.emitter.instruction("mov rax, rdi");                            // the record address is the resource payload
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the default-context fallback
            ctx.emitter.label(&stream);
            ctx.emitter.instruction("cmp rdx, 1");                              // kind 1 marks a plain stream descriptor
            ctx.emitter.instruction(&format!("jne {}", zero));                  // other resources select the default context
            ctx.emitter.instruction("mov rax, rdi");                            // the descriptor indexes the per-stream context table
            abi::emit_call_label(ctx.emitter, "__rt_stream_fd_context_get");
            ctx.emitter.instruction(&format!("jmp {}", done));                  // the recorded record, or 0 for the default context
            ctx.emitter.label(&zero);
            ctx.emitter.instruction("xor eax, eax");                            // payload 0 leaves the active context alone
            ctx.emitter.label(&done);
        }
    }
    Ok(true)
}

/// Runs `body` with `operand`'s context active, then restores the default one.
///
/// This is the ONE routine every context consumer goes through: the option and params builtins,
/// and every opener handed a context (see `runtime_functions::lower`). `body` may leave its
/// result in the result registers; the restore preserves them.
pub(crate) fn with_active_context(
    ctx: &mut FunctionContext<'_>,
    operand: ValueId,
    body: impl FnOnce(&mut FunctionContext<'_>) -> Result<()>,
) -> Result<()> {
    if !emit_context_payload_to_result(ctx, operand)? {
        return body(ctx);
    }
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    emit_context_swap_current(ctx);
    let outcome = body(ctx);
    let payload = swap_payload_reg(ctx);
    abi::emit_pop_reg(ctx.emitter, payload);
    abi::emit_call_label(ctx.emitter, "__rt_stream_context_swap");
    outcome
}

/// Remembers the context an opener was handed on the stream it returned, so later calls on that
/// stream (`stream_socket_enable_crypto()`, `stream_context_get_options($stream)`) see it.
///
/// A call without a result, with a non-boxed result (a string reader, a bool) or without a user
/// context does nothing; the runtime ignores every result that is not a plain stream resource.
pub(crate) fn note_stream_context(
    ctx: &mut FunctionContext<'_>,
    context: ValueId,
    result: Option<ValueId>,
) -> Result<()> {
    let Some(result) = result else {
        return Ok(());
    };
    if !matches!(
        ctx.raw_value_php_type(result)?,
        PhpType::Mixed | PhpType::Union(_)
    ) {
        return Ok(());
    }
    if !emit_context_payload_to_result(ctx, context)? {
        return Ok(());
    }
    let payload = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, payload);
    ctx.load_value_to_result(result)?;
    let record = match ctx.emitter.target.arch {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "rdi",
    };
    abi::emit_pop_reg(ctx.emitter, record);
    abi::emit_call_label(ctx.emitter, "__rt_stream_fd_context_note");
    Ok(())
}

/// Loads a params operand's hash pointer into the result register for `apply_params`.
///
/// Only an associative array can carry `notification`; a boxed value is opened first and anything
/// else (a list, null) answers "nothing to apply".
fn load_params_hash_to_result(ctx: &mut FunctionContext<'_>, params: ValueId) -> Result<bool> {
    match ctx.raw_value_php_type(params)?.codegen_repr() {
        PhpType::AssocArray { .. } => {
            ctx.load_value_to_result(params)?;
            Ok(true)
        }
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(params)?;
            normalize_application_options(ctx);
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Registers the `notification` callable of a params hash on the active context.
fn apply_stream_context_params(ctx: &mut FunctionContext<'_>, params: ValueId) -> Result<()> {
    if load_params_hash_to_result(ctx, params)? {
        abi::emit_call_label(ctx.emitter, "__rt_stream_context_apply_params");
    }
    Ok(())
}

/// Lowers `stream_context_create(options?, params?)`: a fresh record with its own options and
/// notification callback, boxed as a kind-10 resource whose last drop frees the record.
pub(crate) fn lower_stream_context_create(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_context_create", 0, 2)?;
    abi::emit_call_label(ctx.emitter, "__rt_stream_context_new");
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    emit_context_swap_current(ctx);
    if let Some(options) = inst.operands.first().copied() {
        store_stream_context_options(ctx, options, true)?;
    }
    if let Some(params) = inst.operands.get(1).copied() {
        apply_stream_context_params(ctx, params)?;
    }
    abi::emit_pop_reg(ctx.emitter, result);
    emit_context_swap_current(ctx);
    box_stream_fd_or_false_result_kind(ctx, "stream_context_create", ResourceCleanupKind::StreamContext);
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_get_default(options?)`: the default context, with its options set
/// first when given.
pub(crate) fn lower_stream_context_get_default(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_context_get_default", 0, 1)?;
    abi::emit_call_label(ctx.emitter, "__rt_default_context_ensure"); // php allocates the default context here
    if let Some(options) = inst.operands.first().copied() {
        merge_stream_context_options(ctx, options)?;
    }
    emit_fd_result(ctx, crate::codegen_support::runtime::DEFAULT_CONTEXT_PAYLOAD);
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_set_default(options)`: installs the options on the default context.
pub(crate) fn lower_stream_context_set_default(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_set_default", 1)?;
    abi::emit_call_label(ctx.emitter, "__rt_default_context_ensure"); // php allocates the default context here
    merge_stream_context_options(ctx, expect_operand(inst, 0)?)?;           // php merges into the default context's options
    emit_fd_result(ctx, crate::codegen_support::runtime::DEFAULT_CONTEXT_PAYLOAD);
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_set_option(context, options)` and the four-argument form.
pub(crate) fn lower_stream_context_set_option(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_context_set_option", 2, 4)?;
    let context = expect_operand(inst, 0)?;
    with_active_context(ctx, context, |ctx| {
        match inst.operands.len() {
            2 => {
                let options = expect_operand(inst, 1)?;
                merge_stream_context_options(ctx, options)?;
                emit_bool_result(ctx, true);
            }
            4 => {
                lower_stream_context_set_option_4(ctx, inst)?;
            }
            _ => emit_bool_result(ctx, true),
        }
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_set_params(context, params)`: registers `notification` on that context.
pub(crate) fn lower_stream_context_set_params(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_set_params", 2)?;
    let context = expect_operand(inst, 0)?;
    let params = expect_operand(inst, 1)?;
    with_active_context(ctx, context, |ctx| {
        apply_stream_context_params(ctx, params)?;
        emit_bool_result(ctx, true);
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_get_options(context)`.
pub(crate) fn lower_stream_context_get_options(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_get_options", 1)?;
    let context = expect_operand(inst, 0)?;
    with_active_context(ctx, context, |ctx| {
        let empty_label = ctx.next_label("scgo_empty");
        let done_label = ctx.next_label("scgo_done");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                abi::emit_symbol_address(ctx.emitter, "x9", "_stream_context_options");
                ctx.emitter.instruction("ldr x0, [x9]");                        // load the active context's options pointer
                ctx.emitter.instruction(&format!("cbz x0, {}", empty_label));   // allocate an empty hash when no context options exist
                abi::emit_call_label(ctx.emitter, "__rt_incref");
                ctx.emitter.instruction(&format!("b {}", done_label));          // skip the empty-hash fallback after retaining options
                ctx.emitter.label(&empty_label);
                ctx.emitter.instruction("mov x0, #1");                          // pass the empty fallback hash capacity
                ctx.emitter.instruction("mov x1, #7");                          // select Mixed values for the fallback hash
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                ctx.emitter.label(&done_label);
            }
            Arch::X86_64 => {
                abi::emit_symbol_address(ctx.emitter, "r9", "_stream_context_options");
                ctx.emitter.instruction("mov rax, QWORD PTR [r9]");             // load the active context's options pointer
                ctx.emitter.instruction("test rax, rax");                       // test whether a context options pointer exists
                ctx.emitter.instruction(&format!("jz {}", empty_label));        // allocate an empty hash when no context options exist
                ctx.emitter.instruction("mov rdi, rax");                        // pass the options pointer to incref
                abi::emit_call_label(ctx.emitter, "__rt_incref");
                ctx.emitter.instruction(&format!("jmp {}", done_label));        // skip the empty-hash fallback after retaining options
                ctx.emitter.label(&empty_label);
                ctx.emitter.instruction("mov edi, 1");                          // pass the empty fallback hash capacity
                ctx.emitter.instruction("mov esi, 7");                          // select Mixed values for the fallback hash
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                ctx.emitter.label(&done_label);
            }
        }
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Lowers `stream_context_get_params(context)` to php's `["options" => <options>]` array.
///
/// php also reports `notification` once a callback is set; a callable descriptor has no value
/// form to hand back, so only `options` is reported.
pub(crate) fn lower_stream_context_get_params(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "stream_context_get_params", 1)?;
    let context = expect_operand(inst, 0)?;
    with_active_context(ctx, context, |ctx| {
        let (key, key_len) = ctx.data.add_string(b"options");
        let (note_key, note_len) = ctx.data.add_string(b"notification");
        let no_note = ctx.next_label("scgp_no_note");
        let have = ctx.next_label("scgp_have");
        let set = ctx.next_label("scgp_set");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #2");                          // initial capacity of the params hash
                ctx.emitter.instruction("mov x1, #7");                          // Mixed values
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                abi::emit_push_reg(ctx.emitter, "x0");
                abi::emit_symbol_address(ctx.emitter, "x9", "_stream_notification_callback");
                ctx.emitter.instruction("ldr x0, [x9]");                        // the active context's notification value (a Mixed cell)
                ctx.emitter.instruction(&format!("cbz x0, {}", no_note));       // none registered
                abi::emit_call_label(ctx.emitter, "__rt_incref");               // the params hash owns its own reference
                ctx.emitter.instruction("mov x3, x0");                          // value_lo = the cell
                ctx.emitter.instruction("mov x4, #0");                          // value_hi unused
                ctx.emitter.instruction("mov x5, #7");                          // tag: boxed Mixed
                abi::emit_pop_reg(ctx.emitter, "x0");
                abi::emit_symbol_address(ctx.emitter, "x1", &note_key);
                abi::emit_load_int_immediate(ctx.emitter, "x2", note_len as i64);
                abi::emit_call_label(ctx.emitter, "__rt_hash_set");
                abi::emit_push_reg(ctx.emitter, "x0");                          // the possibly grown params hash
                ctx.emitter.label(&no_note);
                abi::emit_symbol_address(ctx.emitter, "x9", "_stream_context_options");
                ctx.emitter.instruction("ldr x0, [x9]");                        // the active context's options
                ctx.emitter.instruction(&format!("cbnz x0, {}", have));         // use them when present
                ctx.emitter.instruction("mov x0, #1");                          // an empty options hash otherwise
                ctx.emitter.instruction("mov x1, #7");                          // Mixed values
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                ctx.emitter.instruction(&format!("b {}", set));                 // already owned
                ctx.emitter.label(&have);
                abi::emit_call_label(ctx.emitter, "__rt_incref");               // the params hash owns its own reference
                ctx.emitter.label(&set);
                ctx.emitter.instruction("mov x3, x0");                          // value_lo = the options hash
                ctx.emitter.instruction("mov x4, #0");                          // value_hi unused for heap pointers
                ctx.emitter.instruction("mov x5, #5");                          // tag: associative array
                abi::emit_pop_reg(ctx.emitter, "x0");
                abi::emit_symbol_address(ctx.emitter, "x1", &key);
                abi::emit_load_int_immediate(ctx.emitter, "x2", key_len as i64);
                abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov edi, 2");                          // initial capacity of the params hash
                ctx.emitter.instruction("mov esi, 7");                          // Mixed values
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                abi::emit_push_reg(ctx.emitter, "rax");
                abi::emit_symbol_address(ctx.emitter, "r9", "_stream_notification_callback");
                ctx.emitter.instruction("mov rax, QWORD PTR [r9]");             // the active context's notification value (a Mixed cell)
                ctx.emitter.instruction("test rax, rax");                       // none registered?
                ctx.emitter.instruction(&format!("jz {}", no_note));            // skip the entry
                abi::emit_call_label(ctx.emitter, "__rt_incref");               // the params hash owns its own reference
                ctx.emitter.instruction("mov rcx, rax");                        // value_lo = the cell
                ctx.emitter.instruction("xor r8d, r8d");                        // value_hi unused
                ctx.emitter.instruction("mov r9d, 7");                          // tag: boxed Mixed
                abi::emit_pop_reg(ctx.emitter, "rdi");
                abi::emit_symbol_address(ctx.emitter, "rsi", &note_key);
                abi::emit_load_int_immediate(ctx.emitter, "rdx", note_len as i64);
                abi::emit_call_label(ctx.emitter, "__rt_hash_set");
                abi::emit_push_reg(ctx.emitter, "rax");                         // the possibly grown params hash
                ctx.emitter.label(&no_note);
                abi::emit_symbol_address(ctx.emitter, "r9", "_stream_context_options");
                ctx.emitter.instruction("mov rax, QWORD PTR [r9]");             // the active context's options
                ctx.emitter.instruction("test rax, rax");                       // present?
                ctx.emitter.instruction(&format!("jnz {}", have));              // use them when present
                ctx.emitter.instruction("mov edi, 1");                          // an empty options hash otherwise
                ctx.emitter.instruction("mov esi, 7");                          // Mixed values
                abi::emit_call_label(ctx.emitter, "__rt_hash_new");
                ctx.emitter.instruction(&format!("jmp {}", set));               // already owned
                ctx.emitter.label(&have);
                abi::emit_call_label(ctx.emitter, "__rt_incref");               // the params hash owns its own reference
                ctx.emitter.label(&set);
                ctx.emitter.instruction("mov rcx, rax");                        // value_lo = the options hash
                ctx.emitter.instruction("xor r8d, r8d");                        // value_hi unused for heap pointers
                ctx.emitter.instruction("mov r9d, 5");                          // tag: associative array
                abi::emit_pop_reg(ctx.emitter, "rdi");
                abi::emit_symbol_address(ctx.emitter, "rsi", &key);
                abi::emit_load_int_immediate(ctx.emitter, "rdx", key_len as i64);
                abi::emit_call_label(ctx.emitter, "__rt_hash_set");
            }
        }
        Ok(())
    })?;
    store_if_result(ctx, inst)
}

/// Lowers `stream_get_contents(stream, length?, offset?)` to `string|false`.
pub(crate) fn lower_stream_get_contents(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count_between(inst, "stream_get_contents", 1, 3)?;
    let stream = expect_operand(inst, 0)?;
    load_stream_fd_to_result(ctx, stream, "stream_get_contents")?;
    if inst.operands.len() == 1 {
        lower_stream_get_contents_read_all(ctx);
        crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
        return store_if_result(ctx, inst);
    }

    let read_all = ctx.next_label("sgc_read_all");
    let skip_seek = ctx.next_label("sgc_skip_seek");
    let wrap_seek = ctx.next_label("sgc_wrap_seek");
    let seek_failed = ctx.next_label("sgc_seek_failed");
    let done = ctx.next_label("sgc_done");

    emit_stream_get_contents_frame_enter(ctx);
    emit_stream_get_contents_save_fd(ctx);
    let length = expect_operand(inst, 1)?;
    require_optional_int(
        ctx.load_value_to_result(length)?.codegen_repr(),
        "stream_get_contents length",
    )?;
    emit_stream_get_contents_save_length(ctx);

    if inst.operands.len() == 3 {
        let offset = expect_operand(inst, 2)?;
        require_int(
            ctx.load_value_to_result(offset)?.codegen_repr(),
            "stream_get_contents offset",
        )?;
        lower_stream_get_contents_seek(ctx, &skip_seek, &wrap_seek, &seek_failed);
    }

    lower_stream_get_contents_bounded_or_all(ctx, &read_all, &done);
    ctx.emitter.label(&read_all);
    lower_stream_get_contents_reload_fd_and_leave_frame(ctx);
    lower_stream_get_contents_read_all(ctx);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Str);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("b {}", done));                    // skip the seek-failure false result after reading successfully
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("jmp {}", done));                  // skip the seek-failure false result after reading successfully
        }
    }
    ctx.emitter.label(&seek_failed);
    emit_stream_get_contents_frame_leave(ctx);
    emit_bool_result(ctx, false);
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &PhpType::Bool);
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}
