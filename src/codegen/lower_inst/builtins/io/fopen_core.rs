//! Purpose:
//! Core fopen dispatch and php filter URL parsing.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Lowers `fopen(filename, mode)` and boxes stream resources or PHP false.
pub(crate) fn lower_fopen(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fopen", 2, 4)?;
    let filename = expect_operand(inst, 0)?;
    let mode = expect_operand(inst, 1)?;
    let filename_literal = optional_const_string_operand(ctx, filename)?;
    if let Some(path) = filename_literal.as_deref() {
        // A php://filter open that only reads goes to the run-time filter reader below, which
        // builds php's whole read chain; other modes keep the literal write-chain stamping, and
        // a mode known only at run time chooses between the two when the call runs.
        if path.starts_with("php://filter/") {
            match optional_const_string_operand(ctx, mode)? {
                Some(literal_mode) if !fopen_mode_only_reads(&literal_mode) => {
                    return lower_literal_php_filter_fopen(ctx, inst, path);
                }
                Some(_) => {}
                None => return lower_literal_php_filter_fopen_runtime_mode(ctx, inst, path),
            }
        }
        // Other literal php:// URLs (stdin, memory, fd/N, ...) take the generic path below,
        // whose `__rt_fopen_maybe_phar` routes them to `__rt_fopen_php_url`.
        if path.starts_with("data://") {
            return lower_literal_data_fopen(ctx, inst, path);
        }
        if path.starts_with("ftp://") {
            return lower_literal_ftp_fopen(ctx, inst, path);
        }
        if path.starts_with("phar://") {
            if literal_fopen_mode_is_write(ctx, mode)? {
                return lower_literal_phar_fopen_write(ctx, inst, path);
            }
            if literal_phar_entry_is_embeddable(path) {
                return lower_literal_phar_fopen_read(ctx, inst, path);
            }
        }
        if path.starts_with("http://") {
            return lower_literal_http_fopen(ctx, inst, path);
        }
        // compress.zlib:// and compress.bzip2:// reach `__rt_stream_url_fopen` through
        // `__rt_fopen_maybe_phar`, which applies each wrapper's mode rules.
    }
    match filename_literal.as_deref() {
        Some(literal) => {
            publish_literal_stream_decoders(ctx, literal);
            if literal.starts_with("phar://") {
                publish_dynamic_phar_function_pointers(ctx);
            }
        }
        None => {
            publish_dynamic_phar_function_pointers(ctx);
            publish_dynamic_phar_write_function_pointer(ctx);
        }
    }
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            load_string_to_result(ctx, filename, "fopen filename")?;
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, mode, "fopen mode")?;
            ctx.emitter.instruction("mov x3, x1");                              // pass the mode pointer in the runtime helper's secondary string slot
            ctx.emitter.instruction("mov x4, x2");                              // pass the mode length in the runtime helper's secondary string slot
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            load_string_to_result(ctx, filename, "fopen filename")?;
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, mode, "fopen mode")?;
            ctx.emitter.instruction("mov rdi, rax");                            // pass the mode pointer while the filename remains on the stack
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the mode length while the filename remains on the stack
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fopen_maybe_phar");
    box_stream_fd_or_false_result(ctx, "fopen");
    store_if_result(ctx, inst)
}

/// Returns whether an `fopen()` mode only reads: it names 'r' and none of 'w', 'a', '+'. The
/// run-time twin is `__rt_fopen_mode_only_reads`.
fn fopen_mode_only_reads(mode: &str) -> bool {
    mode.contains('r') && !mode.contains(['w', 'a', '+'])
}

/// Lowers `fopen("php://filter/...", $mode)` when only the URL is literal: a mode that only
/// reads takes the run-time filter reader, any other mode the literal write-chain stamping.
fn lower_literal_php_filter_fopen_runtime_mode(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    let mode = expect_operand(inst, 1)?;
    let stamp = ctx.next_label("php_filter_fopen_stamp");
    let done = ctx.next_label("php_filter_fopen_done");
    publish_literal_stream_decoders(ctx, path);
    load_string_to_result(ctx, mode, "fopen mode")?;
    abi::emit_call_label(ctx.emitter, "__rt_fopen_mode_only_reads");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz x0, {stamp}"));               // a writing mode keeps the literal stamping
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("test rax, rax");                           // does the mode only read?
            ctx.emitter.instruction(&format!("jz {stamp}"));                    // a writing mode keeps the literal stamping
        }
    }
    emit_runtime_fopen_literal_result(ctx, path, mode)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => ctx.emitter.instruction(&format!("b {done}")),         // skip the stamping open
        Arch::X86_64 => ctx.emitter.instruction(&format!("jmp {done}")),        // skip the stamping open
    }
    ctx.emitter.label(&stamp);
    emit_literal_php_filter_fopen_result(ctx, inst, path)?;
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Emits the boxed `fopen()` result for a compile-time literal path without storing it.
pub(super) fn emit_literal_fopen_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    let mode = expect_operand(inst, 1)?;
    // php:// URLs (stdin, memory, fd/N, ...) reach `__rt_fopen_php_url` through the
    // runtime open below, which owns their range checks, warnings and origin stamps.
    if path.starts_with("data://") {
        return emit_literal_data_fopen_result(ctx, path);
    }
    if path.starts_with("ftp://") {
        return emit_literal_ftp_fopen_result(ctx, path);
    }
    if path.starts_with("phar://") {
        if literal_fopen_mode_is_write(ctx, mode)? {
            return emit_literal_phar_fopen_write_result(ctx, path);
        }
        if literal_phar_entry_is_embeddable(path) {
            return emit_literal_phar_fopen_read_result(ctx, path);
        }
        publish_dynamic_phar_function_pointers(ctx);
    }
    if path.starts_with("http://") {
        return emit_literal_http_fopen_result(ctx, path);
    }
    emit_runtime_fopen_literal_result(ctx, path, mode)
}

/// Whether a literal read-mode `phar://` entry is readable while compiling and can be embedded.
/// An alias bound by `new Phar(..., $alias)` or an archive the program writes before opening it
/// is not, and is opened at run time like a computed URL — php always opens it then.
fn literal_phar_entry_is_embeddable(path: &str) -> bool {
    crate::codegen::phar_stream::extract_phar_entry(path).is_some()
}

/// Emits a runtime `fopen()` call for a literal path and the caller's mode operand.
pub(super) fn emit_runtime_fopen_literal_result(
    ctx: &mut FunctionContext<'_>,
    path: &str,
    mode: ValueId,
) -> Result<()> {
    let (path_label, path_len) = ctx.data.add_string(path.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &path_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", path_len));         // pass the literal fopen path byte length
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            load_string_to_result(ctx, mode, "fopen mode")?;
            ctx.emitter.instruction("mov x3, x1");                              // pass the fopen mode pointer with the literal path
            ctx.emitter.instruction("mov x4, x2");                              // pass the fopen mode length with the literal path
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rax", &path_label);
            ctx.emitter.instruction(&format!("mov rdx, {}", path_len));         // pass the literal fopen path byte length
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            load_string_to_result(ctx, mode, "fopen mode")?;
            ctx.emitter.instruction("mov rdi, rax");                            // pass the fopen mode pointer with the literal path
            ctx.emitter.instruction("mov rsi, rdx");                            // pass the fopen mode length with the literal path
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fopen_maybe_phar");
    box_stream_fd_or_false_result(ctx, "fopen");
    Ok(())
}

/// Lowers a literal `fopen("php://filter/...", ...)` by opening and filtering `resource=`.
pub(super) fn lower_literal_php_filter_fopen(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    emit_literal_php_filter_fopen_result(ctx, inst, path)?;
    store_if_result(ctx, inst)
}

/// Emits the boxed result of a literal `php://filter` open through compile-time filter stamping:
/// opens `resource=` and stamps the first filter on the requested chains, without storing it.
fn emit_literal_php_filter_fopen_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    let Some((mode_bits, filter_id, resource)) = parse_php_filter_url(path) else {
        emit_fd_result(ctx, -1);
        box_stream_fd_or_false_result(ctx, "fopen_php_filter");
        return Ok(());
    };
    emit_literal_fopen_result(ctx, inst, &resource)?;
    if mode_bits != 0 {
        emit_php_filter_table_stamps(ctx, mode_bits, filter_id);
    }
    Ok(())
}

/// Parses `php://filter/[read=|write=]filter/resource=path` for literal `fopen`.
pub(super) fn parse_php_filter_url(path: &str) -> Option<(u8, u8, String)> {
    let spec = path.strip_prefix("php://filter/")?;
    let (filter_part, resource) = spec.split_once("/resource=")?;
    if resource.is_empty() || resource.starts_with("php://filter") {
        return None;
    }
    let (mode_bits, filters) = if let Some(filters) = filter_part.strip_prefix("read=") {
        (1u8, filters)
    } else if let Some(filters) = filter_part.strip_prefix("write=") {
        (2u8, filters)
    } else {
        (3u8, filter_part)
    };
    let first_filter = filters.split('|').next().unwrap_or("");
    let filter_id = stream_filter_id(first_filter).unwrap_or(0);
    let mode_bits = if filter_id == 0 { 0 } else { mode_bits };
    Some((mode_bits, filter_id, resource.to_string()))
}

