//! Purpose:
//! Core fopen dispatch and php filter URL parsing.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;
use crate::codegen_support::fd_tables::{self, FdTable};

/// Lowers `fopen(filename, mode)` and boxes stream resources or PHP false.
pub(crate) fn lower_fopen(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count_between(inst, "fopen", 2, 4)?;
    let filename = expect_operand(inst, 0)?;
    let mode = expect_operand(inst, 1)?;
    let filename_literal = optional_const_string_operand(ctx, filename)?;
    if let Some(path) = filename_literal.as_deref() {
        if path.starts_with("php://filter/") {
            return lower_literal_php_filter_fopen(ctx, inst, path);
        }
        if let Some(fd) = php_standard_stream_fd(path).or_else(|| php_fd_stream(path)) {
            emit_owned_descriptor(ctx, fd);
            box_stream_fd_or_false_result(ctx, "fopen");
            return store_if_result(ctx, inst);
        }
        if is_php_memory_stream(path) {
            abi::emit_call_label(ctx.emitter, "__rt_tmpfile");
            box_stream_fd_or_false_result(ctx, "fopen");
            return store_if_result(ctx, inst);
        }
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
            return lower_literal_phar_fopen_read(ctx, inst, path);
        }
        if path.starts_with("http://") {
            return lower_literal_http_fopen(ctx, inst, path);
        }
        if path.starts_with("https://") {
            return lower_literal_https_fopen(ctx, inst, path);
        }
        if path.starts_with("compress.zlib://") {
            return lower_literal_compress_zlib_fopen(ctx, inst, path);
        }
        if path.starts_with("compress.bzip2://") {
            return lower_literal_compress_bzip2_fopen(ctx, inst, path);
        }
    }
    if filename_literal.is_none() {
        publish_dynamic_phar_function_pointers(ctx);
        publish_dynamic_phar_write_function_pointer(ctx);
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

/// Opens an independently owned duplicate for php standard-stream and fd wrapper literals.
fn emit_owned_descriptor(ctx: &mut FunctionContext<'_>, fd: i64) {
    let argument = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_load_int_immediate(ctx.emitter, argument, fd);
    let symbol = ctx.emitter.target.extern_symbol("dup");
    abi::emit_call_label(ctx.emitter, &symbol);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("sxtw x0, w0");                             // preserve a negative C int failure for resource boxing
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("movsxd rax, eax");                         // preserve a negative C int failure for resource boxing
        }
    }
    // -- tag the duplicate as a php:// wrapper stream: PHP reads it without the plain-file
    //    greedy fread(), so a short read must not set EOF (a failed dup lands in the sink) --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, FdTable::PhpWrapperFds, "x0", "x9");
            ctx.emitter.instruction("mov w10, #1");                             // php:// wrapper marker value
            ctx.emitter.instruction("strb w10, [x9]");                          // _php_wrapper_fds[fd] = 1
        }
        Arch::X86_64 => {
            fd_tables::emit_fd_slot_grow_address(ctx.emitter, FdTable::PhpWrapperFds, "rax", "r9");
            ctx.emitter.instruction("mov BYTE PTR [r9], 1");                    // _php_wrapper_fds[fd] = 1
        }
    }
}

/// Emits the boxed `fopen()` result for a compile-time literal path without storing it.
pub(super) fn emit_literal_fopen_result(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    let mode = expect_operand(inst, 1)?;
    emit_literal_open_result(ctx, path, Some(mode))
}

/// Emits a read-only literal open used by `file_get_contents()` filter chains.
pub(super) fn emit_literal_fopen_read_result(
    ctx: &mut FunctionContext<'_>,
    path: &str,
) -> Result<()> {
    emit_literal_open_result(ctx, path, None)
}

/// Emits the boxed open result for a literal path and an optional mode operand.
fn emit_literal_open_result(
    ctx: &mut FunctionContext<'_>,
    path: &str,
    mode: Option<ValueId>,
) -> Result<()> {
    if let Some(fd) = php_standard_stream_fd(path).or_else(|| php_fd_stream(path)) {
        emit_owned_descriptor(ctx, fd);
        box_stream_fd_or_false_result(ctx, "fopen");
        return Ok(());
    }
    if is_php_memory_stream(path) {
        abi::emit_call_label(ctx.emitter, "__rt_tmpfile");
        box_stream_fd_or_false_result(ctx, "fopen");
        return Ok(());
    }
    if path.starts_with("data://") {
        return emit_literal_data_fopen_result(ctx, path);
    }
    if path.starts_with("ftp://") {
        return emit_literal_ftp_fopen_result(ctx, path);
    }
    if path.starts_with("phar://") {
        if let Some(mode) = mode {
            if literal_fopen_mode_is_write(ctx, mode)? {
                return emit_literal_phar_fopen_write_result(ctx, path);
            }
        }
        return emit_literal_phar_fopen_read_result(ctx, path);
    }
    if path.starts_with("http://") {
        return emit_literal_http_fopen_result(ctx, path);
    }
    emit_runtime_fopen_literal_result(ctx, path, mode)
}

/// Emits a runtime `fopen()` call for a literal path and an optional mode operand.
///
/// A missing mode selects the read-only `"r"` spelling used by
/// `file_get_contents()`'s filter-resource open.
pub(super) fn emit_runtime_fopen_literal_result(
    ctx: &mut FunctionContext<'_>,
    path: &str,
    mode: Option<ValueId>,
) -> Result<()> {
    let (path_label, path_len) = ctx.data.add_string(path.as_bytes());
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_symbol_address(ctx.emitter, "x1", &path_label);
            ctx.emitter.instruction(&format!("mov x2, #{}", path_len));         // pass the literal fopen path byte length
            abi::emit_push_reg_pair(ctx.emitter, "x1", "x2");
            if let Some(mode) = mode {
                load_string_to_result(ctx, mode, "fopen mode")?;
                ctx.emitter.instruction("mov x3, x1");                          // pass the fopen mode pointer with the literal path
                ctx.emitter.instruction("mov x4, x2");                          // pass the fopen mode length with the literal path
            } else {
                let (mode_label, mode_len) = ctx.data.add_string(b"r");
                abi::emit_symbol_address(ctx.emitter, "x3", &mode_label);
                ctx.emitter.instruction(&format!("mov x4, #{}", mode_len));     // pass the read-only mode length
            }
            abi::emit_pop_reg_pair(ctx.emitter, "x1", "x2");
        }
        Arch::X86_64 => {
            abi::emit_symbol_address(ctx.emitter, "rax", &path_label);
            ctx.emitter.instruction(&format!("mov rdx, {}", path_len));         // pass the literal fopen path byte length
            abi::emit_push_reg_pair(ctx.emitter, "rax", "rdx");
            if let Some(mode) = mode {
                load_string_to_result(ctx, mode, "fopen mode")?;
                ctx.emitter.instruction("mov rdi, rax");                        // pass the fopen mode pointer with the literal path
                ctx.emitter.instruction("mov rsi, rdx");                        // pass the fopen mode length with the literal path
            } else {
                let (mode_label, mode_len) = ctx.data.add_string(b"r");
                abi::emit_symbol_address(ctx.emitter, "rdi", &mode_label);
                ctx.emitter.instruction(&format!("mov rsi, {}", mode_len));     // pass the read-only mode length
            }
            abi::emit_pop_reg_pair(ctx.emitter, "rax", "rdx");
        }
    }
    abi::emit_call_label(ctx.emitter, "__rt_fopen_maybe_phar");
    box_stream_fd_or_false_result(ctx, "fopen");
    Ok(())
}

/// Parsed `php://filter/...` URL with every known filter in application order.
pub(super) struct PhpFilterUrl {
    /// Read-chain filter ids, innermost resource first.
    pub read_ids: Vec<u8>,
    /// Write-chain filter ids, innermost resource first.
    pub write_ids: Vec<u8>,
    /// Filter names the runtime cannot create; php-src warns and continues.
    pub unknown: Vec<String>,
    /// The resource path opened after the filter segments.
    pub resource: String,
}

/// Lowers a literal `fopen("php://filter/...", ...)` by opening and filtering `resource=`.
pub(super) fn lower_literal_php_filter_fopen(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    let mode = expect_operand(inst, 1)?;
    let mode_bits = fopen_mode_bits(ctx, mode)?;
    let Some(spec) = parse_php_filter_url(path, mode_bits) else {
        emit_fd_result(ctx, -1);
        box_stream_fd_or_false_result(ctx, "fopen_php_filter");
        return store_if_result(ctx, inst);
    };
    let allowed = ctx.next_label("php_filter_allowed");
    let done = ctx.next_label("php_filter_done");
    emit_php_filter_max_guard(
        ctx,
        inst,
        3,
        spec.read_ids.len(),
        spec.write_ids.len(),
        &allowed,
    )?;
    emit_function_warning(
        ctx,
        "fopen",
        "Failed to open stream: too many filters",
    );
    emit_fd_result(ctx, -1);
    box_stream_fd_or_false_result(ctx, "fopen_php_filter");
    store_if_result(ctx, inst)?;
    abi::emit_jump(ctx.emitter, &done);
    ctx.emitter.label(&allowed);
    for name in &spec.unknown {
        emit_function_warning(ctx, "fopen", &format!("Unable to create filter ({name})"));
    }
    emit_literal_fopen_result(ctx, inst, &spec.resource)?;
    emit_php_filter_chain_stamps(ctx, &spec.read_ids, &spec.write_ids);
    store_if_result(ctx, inst)?;
    ctx.emitter.label(&done);
    Ok(())
}

/// Returns the read/write direction bits for a literal `fopen()` mode.
///
/// A dynamic mode conservatively enables both directions; php-src's mode letters
/// are `r`, `w`, `a`, `c`, `x`, and `+`, with `b`/`t`/`e` modifiers that do not
/// change the direction.
fn fopen_mode_bits(ctx: &FunctionContext<'_>, mode: ValueId) -> Result<u8> {
    let Some(text) = optional_const_string_operand(ctx, mode)? else {
        return Ok(3);
    };
    let mut bits = 0;
    if text.contains('r') || text.contains('+') {
        bits |= 1;
    }
    if text.contains('w') || text.contains('+') || text.contains('a')
        || text.contains('c') || text.contains('x')
    {
        bits |= 2;
    }
    Ok(bits)
}

/// Parses `php://filter/[read=|write=]filter[|filter...]/.../resource=path`.
///
/// Bare segments apply to the directions selected by `mode_bits`; `read=` and
/// `write=` segments apply only to their chain. Filter names are split on `|`
/// before percent-decoding, matching php-src's `php_strtok_r` + `php_url_decode`
/// order. Nested `php://filter` resources are flattened so the inner chain runs
/// before the outer one and the count limit covers the combined chain.
pub(super) fn parse_php_filter_url(path: &str, mode_bits: u8) -> Option<PhpFilterUrl> {
    let spec = path.strip_prefix("php://filter/")?;
    let (filter_part, resource) = spec.split_once("/resource=")?;
    if resource.is_empty() {
        return None;
    }
    let mut read_ids = Vec::new();
    let mut write_ids = Vec::new();
    let mut unknown = Vec::new();
    for segment in filter_part.split('/') {
        if segment.is_empty() {
            continue;
        }
        let (read_chain, write_chain, filters) =
            if segment.get(..5).is_some_and(|prefix| prefix.eq_ignore_ascii_case("read=")) {
                (true, false, &segment[5..])
            } else if segment.get(..6).is_some_and(|prefix| prefix.eq_ignore_ascii_case("write=")) {
                (false, true, &segment[6..])
            } else {
                (mode_bits & 1 != 0, mode_bits & 2 != 0, segment)
            };
        for raw in filters.split('|') {
            if raw.is_empty() {
                continue;
            }
            let name = percent_decode_filter_name(raw);
            match stream_filter_id(&name) {
                Some(id) => {
                    if read_chain {
                        read_ids.push(id);
                    }
                    if write_chain {
                        write_ids.push(id);
                    }
                }
                None => unknown.push(name),
            }
        }
    }
    let resource = if resource.starts_with("php://filter/") {
        let inner = parse_php_filter_url(resource, mode_bits)?;
        read_ids.splice(0..0, inner.read_ids);
        write_ids.splice(0..0, inner.write_ids);
        unknown.splice(0..0, inner.unknown);
        inner.resource
    } else {
        resource.to_string()
    };
    Some(PhpFilterUrl {
        read_ids,
        write_ids,
        unknown,
        resource,
    })
}

/// Decodes php-src's `php_url_decode` rules for one filter token.
fn percent_decode_filter_name(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                if let (Some(high), Some(low)) = (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2])) {
                    decoded.push(high * 16 + low);
                    index += 3;
                    continue;
                }
                decoded.push(b'%');
            }
            b'+' => decoded.push(b' '),
            byte => decoded.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Maps one ASCII hexadecimal digit to its value.
fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
