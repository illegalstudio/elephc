//! Purpose:
//! PHP filter stamps and compile-time data URI streams.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io`.
//!
//! Key details:
//! - Preserves target-aware ABI handling, runtime calls, and result ownership.

use super::*;

/// Branches to `allowed` unless PHP 8.6's `filter.max_filter_count` rejects the chain.
///
/// Without a context argument php-src uses the default limit of 16; a context
/// argument reads `filter.max_filter_count` from the shared option store at run
/// time. A negative value disables the limit, matching php-src. The caller emits
/// the "too many filters" warning and the `false` result on the fall-through path.
pub(super) fn emit_php_filter_max_guard(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    context_index: usize,
    read_count: usize,
    write_count: usize,
    allowed: &str,
) -> Result<()> {
    if crate::codegen_support::compile_php_version() < crate::php_version::PhpVersion::Php86 {
        abi::emit_jump(ctx.emitter, allowed);
        return Ok(());
    }
    let has_context = match inst.operands.get(context_index).copied() {
        Some(context) => !super::phar_read::operand_is_statically_null(ctx, context)?,
        None => false,
    };
    if !has_context {
        if read_count <= 16 && write_count <= 16 {
            abi::emit_jump(ctx.emitter, allowed);
        }
        return Ok(());
    }
    let (filter_label, filter_len) = ctx.data.add_string(b"filter");
    let (option_label, option_len) = ctx.data.add_string(b"max_filter_count");
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_int_immediate(ctx.emitter, "x9", 16);
            abi::emit_store_to_sp(ctx.emitter, "x9", 0);
            abi::emit_symbol_address(ctx.emitter, "x0", &filter_label);
            abi::emit_load_int_immediate(ctx.emitter, "x1", filter_len as i64);
            abi::emit_symbol_address(ctx.emitter, "x2", &option_label);
            abi::emit_load_int_immediate(ctx.emitter, "x3", option_len as i64);
            ctx.emitter.instruction("mov x4, sp");                              // out-parameter for the resolved limit
            abi::emit_call_label(ctx.emitter, "__rt_get_int_context_option");
            ctx.emitter.instruction("ldr x9, [sp]");                            // load the resolved max_filter_count
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction("cmp x9, #0");                              // a negative limit disables the check
            ctx.emitter.instruction(&format!("b.lt {}", allowed));              // negative limit disables the check
            ctx.emitter.instruction(&format!("cmp x9, #{}", read_count));       // compare the read-chain count
            ctx.emitter.instruction("b.lt 1f");                                 // the read chain exceeds the limit
            ctx.emitter.instruction(&format!("cmp x9, #{}", write_count));      // compare the write-chain count
            ctx.emitter.instruction("b.lt 1f");                                 // the write chain exceeds the limit
            abi::emit_jump(ctx.emitter, allowed);
            ctx.emitter.label("1");
        }
        Arch::X86_64 => {
            abi::emit_load_int_immediate(ctx.emitter, "r9", 16);
            abi::emit_store_to_sp(ctx.emitter, "r9", 0);
            abi::emit_symbol_address(ctx.emitter, "rdi", &filter_label);
            abi::emit_load_int_immediate(ctx.emitter, "rsi", filter_len as i64);
            abi::emit_symbol_address(ctx.emitter, "rdx", &option_label);
            abi::emit_load_int_immediate(ctx.emitter, "rcx", option_len as i64);
            ctx.emitter.instruction("mov r8, rsp");                             // out-parameter for the resolved limit
            abi::emit_call_label(ctx.emitter, "__rt_get_int_context_option");
            ctx.emitter.instruction("mov r9, QWORD PTR [rsp]");                 // load the resolved max_filter_count
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.instruction("cmp r9, 0");                               // a negative limit disables the check
            ctx.emitter.instruction(&format!("jl {}", allowed));                // negative limit disables the check
            ctx.emitter.instruction(&format!("cmp r9, {}", read_count));        // compare the read-chain count
            ctx.emitter.instruction("jl 1f");                                   // the read chain exceeds the limit
            ctx.emitter.instruction(&format!("cmp r9, {}", write_count));       // compare the write-chain count
            ctx.emitter.instruction("jl 1f");                                   // the write chain exceeds the limit
            abi::emit_jump(ctx.emitter, allowed);
            ctx.emitter.label("1");
        }
    }
    Ok(())
}

/// Records every parsed `php://filter` chain id on a successfully opened resource.
pub(super) fn emit_php_filter_chain_stamps(
    ctx: &mut FunctionContext<'_>,
    read_ids: &[u8],
    write_ids: &[u8],
) {
    if read_ids.is_empty() && write_ids.is_empty() {
        return;
    }
    let done_label = ctx.next_label("php_filter_done");
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("ldr x9, [x0]");                            // load the boxed fopen result tag
            ctx.emitter.instruction("cmp x9, #9");                              // test whether fopen returned a resource
            ctx.emitter.instruction(&format!("b.ne {}", done_label));           // leave false results unmodified
            abi::emit_store_to_sp(ctx.emitter, "x0", 0);
            for (direction, ids) in [(0u8, read_ids), (1u8, write_ids)] {
                for &id in ids {
                    abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
                    ctx.emitter.instruction("ldr x0, [x0, #8]");                // load the descriptor payload from the boxed resource
                    ctx.emitter.instruction(&format!("mov x1, #{}", direction)); // select the read/write chain
                    ctx.emitter.instruction(&format!("mov x2, #{}", id));       // materialize the chain filter id
                    ctx.emitter.instruction("mov x3, #0");                      // append to the direction chain
                    abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
                }
            }
            abi::emit_load_temporary_stack_slot(ctx.emitter, "x0", 0);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.label(&done_label);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r9, QWORD PTR [rax]");                 // load the boxed fopen result tag
            ctx.emitter.instruction("cmp r9, 9");                               // test whether fopen returned a resource
            ctx.emitter.instruction(&format!("jne {}", done_label));            // leave false results unmodified
            abi::emit_store_to_sp(ctx.emitter, "rax", 0);
            for (direction, ids) in [(0u8, read_ids), (1u8, write_ids)] {
                for &id in ids {
                    abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 0);
                    ctx.emitter.instruction("mov rdi, QWORD PTR [rax + 8]");    // load the descriptor payload from the boxed resource
                    ctx.emitter.instruction(&format!("mov esi, {}", direction)); // select the read/write chain
                    ctx.emitter.instruction(&format!("mov edx, {}", id));       // materialize the chain filter id
                    ctx.emitter.instruction("xor ecx, ecx");                    // append to the direction chain
                    abi::emit_call_label(ctx.emitter, "__rt_stream_filter_chain_add");
                }
            }
            abi::emit_load_temporary_stack_slot(ctx.emitter, "rax", 0);
            abi::emit_release_temporary_stack(ctx.emitter, 16);
            ctx.emitter.label(&done_label);
        }
    }
}

/// Lowers a literal `fopen("data://...", ...)` through an in-memory data stream.
pub(super) fn lower_literal_data_fopen(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    path: &str,
) -> Result<()> {
    emit_literal_data_fopen_result(ctx, path)?;
    store_if_result(ctx, inst)
}

/// Emits the boxed result for a literal `data://` stream open.
pub(super) fn emit_literal_data_fopen_result(ctx: &mut FunctionContext<'_>, path: &str) -> Result<()> {
    match decode_data_uri_for_fopen(path) {
        Some(bytes) => {
            let (symbol, len) = ctx.data.add_string(&bytes);
            match ctx.emitter.target.arch {
                Arch::AArch64 => {
                    abi::emit_symbol_address(ctx.emitter, "x0", &symbol);
                    ctx.emitter.instruction(&format!("mov x1, #{}", len));      // pass the decoded data:// payload byte length
                }
                Arch::X86_64 => {
                    abi::emit_symbol_address(ctx.emitter, "rdi", &symbol);
                    ctx.emitter.instruction(&format!("mov rsi, {}", len));      // pass the decoded data:// payload byte length
                }
            }
            abi::emit_call_label(ctx.emitter, "__rt_data_stream");
        }
        None => match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction("mov x0, #-1");                         // unparseable data:// URI lowers to PHP false
            }
            Arch::X86_64 => {
                ctx.emitter.instruction("mov rax, -1");                         // unparseable data:// URI lowers to PHP false
            }
        },
    }
    box_stream_fd_or_false_result(ctx, "fopen_data");
    Ok(())
}

/// Decodes a literal `data://[mediatype][;base64],payload` URL for EIR `fopen`.
pub(super) fn decode_data_uri_for_fopen(path: &str) -> Option<Vec<u8>> {
    let rest = path.strip_prefix("data://")?;
    let comma = rest.find(',')?;
    let meta = &rest[..comma];
    let payload = &rest[comma + 1..];
    if meta.to_ascii_lowercase().ends_with(";base64") {
        base64_decode_for_data_uri(payload)
    } else {
        Some(percent_decode_for_data_uri(payload))
    }
}

/// Decodes a base64 payload for a compile-time `data://` stream.
pub(super) fn base64_decode_for_data_uri(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in input.as_bytes() {
        if c == b'=' {
            break;
        }
        if c.is_ascii_whitespace() {
            continue;
        }
        acc = (acc << 6) | base64_sextet_for_data_uri(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// Converts one base64 byte into its six-bit value for `data://` decoding.
pub(super) fn base64_sextet_for_data_uri(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a') as u32 + 26),
        b'0'..=b'9' => Some((c - b'0') as u32 + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Percent-decodes a `data://` payload for compile-time stream materialization.
pub(super) fn percent_decode_for_data_uri(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(hi), Some(lo)) => {
                        out.push((hi * 16 + lo) as u8);
                        i += 3;
                    }
                    _ => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    out
}

