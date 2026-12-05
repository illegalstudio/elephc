//! Purpose:
//! Lowers the two internal TLS PSK setup builtins used by the PHP 8.6
//! stream-context prelude: `__elephc_tls_adapter_addr()` and
//! `__elephc_tls_set_psk_client($descriptor, $adapter)`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_14`.
//!
//! Key details:
//! - The adapter address is the shared callable adapter
//!   `__rt_curl_invoke_callback`; this lowering references a local runtime label,
//!   not a curl or TLS bridge symbol, so the runtime stays bridge-neutral.
//! - The setter stores the normalized descriptor and adapter address in the
//!   process-wide TLS slots read by the `https://` runtime helper. Both pointers
//!   are borrowed from the PHP-rooted callable descriptor and never freed here.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::Result;
use crate::ir::Instruction;

use super::super::{expect_operand, store_if_result};

/// Lowers `__elephc_tls_adapter_addr()` to the shared callable adapter address.
pub(crate) fn lower_tls_adapter_addr(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_adapter_addr", 0)?;
    abi::emit_extern_symbol_address(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        "__rt_curl_invoke_callback",
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_psk_client($descriptor, $adapter)` into the TLS slots.
pub(crate) fn lower_tls_set_psk_client(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_psk_client", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let result = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_reg(descriptor, result)?;
    abi::emit_push_reg(ctx.emitter, result);
    ctx.load_value_to_reg(adapter, result)?;
    abi::emit_store_reg_to_symbol(ctx.emitter, result, "_tls_psk_client_adapter", 0);
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, "_tls_psk_client_descriptor", 0);
    abi::emit_load_int_immediate(ctx.emitter, result, 0x7fff_ffff_ffff_fffe);
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_mark_early_data($stream)` by copying the last HTTPS
/// early-data flag onto the supplied stream descriptor.
pub(crate) fn lower_tls_mark_early_data(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_mark_early_data", 1)?;
    let stream = expect_operand(inst, 0)?;
    crate::codegen::lower_inst::builtins::io::load_stream_fd_to_result(
        ctx,
        stream,
        "__elephc_tls_mark_early_data",
    )?;
    let fd = abi::int_result_reg(ctx.emitter);
    let skip = ctx.next_label("tls_mark_early_data_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x9", "_https_early_data_attempted", 0);
            ctx.emitter.instruction(&format!("cbz x9, {skip}"));                // no 0-RTT attempt: leave the stream unmarked
            ctx.emitter.instruction(&format!(
                "mov x10, #{}",
                crate::codegen_support::runtime::FD_TABLE_SLOTS
            ));                                                                 // fd table capacity
            ctx.emitter.instruction(&format!("cmp {fd}, x10"));                 // is the stream fd inside the flag table?
            ctx.emitter.instruction(&format!("b.hs {skip}"));                   // out of range: leave it unmarked
            abi::emit_load_symbol_to_reg(ctx.emitter, "x11", "_https_early_data_status", 0);
            abi::emit_symbol_address(ctx.emitter, "x12", "_https_early_data_flags");
            ctx.emitter.instruction(&format!("strb w11, [x12, {fd}]"));         // publish the early-data status for this stream
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_https_early_data_attempted", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no 0-RTT attempt: leave the stream unmarked
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the status publication
            ctx.emitter.instruction(&format!(
                "mov r11, {}",
                crate::codegen_support::runtime::FD_TABLE_SLOTS
            ));                                                                 // fd table capacity
            ctx.emitter.instruction(&format!("cmp {fd}, r11"));                 // is the stream fd inside the flag table?
            ctx.emitter.instruction(&format!("jae {skip}"));                    // out of range: leave it unmarked
            abi::emit_load_symbol_to_reg(ctx.emitter, "r11", "_https_early_data_status", 0);
            abi::emit_symbol_address(ctx.emitter, "r10", "_https_early_data_flags");
            ctx.emitter.instruction(&format!("mov BYTE PTR [r10 + {fd}], r11b")); // publish the early-data status for this stream
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(ctx.emitter, fd, 0x7fff_ffff_ffff_fffe);
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_server_session_get_cb($descriptor, $adapter)` through the
/// published bridge slot.
pub(crate) fn lower_tls_set_server_session_get_cb(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_server_session_get_cb", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let skip = ctx.next_label("tls_set_server_session_get_cb_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_server_session_get_cb_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the global unset
            ctx.load_value_to_reg(descriptor, "x0")?;                          // descriptor argument
            ctx.load_value_to_reg(adapter, "x1")?;                             // adapter address argument
            ctx.emitter.instruction("blr x10");                                 // install/clear the bridge callback
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_server_session_get_cb_fn", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no TLS bridge: leave the global unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(descriptor, "rdi")?;                         // descriptor argument
            ctx.load_value_to_reg(adapter, "rsi")?;                            // adapter address argument
            ctx.emitter.instruction("call r10");                                // install/clear the bridge callback
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_server_session_remove_cb($descriptor, $adapter)` through the
/// published bridge slot.
pub(crate) fn lower_tls_set_server_session_remove_cb(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_server_session_remove_cb", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let skip = ctx.next_label("tls_set_server_session_remove_cb_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_server_session_remove_cb_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the global unset
            ctx.load_value_to_reg(descriptor, "x0")?;                          // descriptor argument
            ctx.load_value_to_reg(adapter, "x1")?;                             // adapter address argument
            ctx.emitter.instruction("blr x10");                                 // install/clear the bridge callback
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_server_session_remove_cb_fn", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no TLS bridge: leave the global unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(descriptor, "rdi")?;                         // descriptor argument
            ctx.load_value_to_reg(adapter, "rsi")?;                            // adapter address argument
            ctx.emitter.instruction("call r10");                                // install/clear the bridge callback
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_server_psk_cb($descriptor, $adapter)` through the
/// published bridge slot.
pub(crate) fn lower_tls_set_server_psk_cb(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_server_psk_cb", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let skip = ctx.next_label("tls_set_server_psk_cb_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_server_psk_cb_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the global unset
            ctx.load_value_to_reg(descriptor, "x0")?;                          // descriptor argument
            ctx.load_value_to_reg(adapter, "x1")?;                             // adapter address argument
            ctx.emitter.instruction("blr x10");                                 // install/clear the bridge callback
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_server_psk_cb_fn", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no TLS bridge: leave the global unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(descriptor, "rdi")?;                         // descriptor argument
            ctx.load_value_to_reg(adapter, "rsi")?;                            // adapter address argument
            ctx.emitter.instruction("call r10");                                // install/clear the bridge callback
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_early_data_cb($descriptor, $adapter)` through the
/// published bridge slot.
pub(crate) fn lower_tls_set_early_data_cb(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_early_data_cb", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let skip = ctx.next_label("tls_set_early_data_cb_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_early_data_cb_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the global unset
            ctx.load_value_to_reg(descriptor, "x0")?;                          // descriptor argument
            ctx.load_value_to_reg(adapter, "x1")?;                             // adapter address argument
            ctx.emitter.instruction("blr x10");                                 // install/clear the bridge callback
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_early_data_cb_fn", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no TLS bridge: leave the global unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(descriptor, "rdi")?;                         // descriptor argument
            ctx.load_value_to_reg(adapter, "rsi")?;                            // adapter address argument
            ctx.emitter.instruction("call r10");                                // install/clear the bridge callback
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_max_early_data($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_max_early_data(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_max_early_data", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_max_early_data_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_max_early_data_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the limit unset
            ctx.load_value_to_reg(value, "x0")?;                               // limit argument
            ctx.emitter.instruction("blr x10");                                 // store the server early-data limit
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_max_early_data_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: leave the limit unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // limit argument
            ctx.emitter.instruction("call r10");                                // store the server early-data limit
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_session_cache($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_session_cache(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_session_cache", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_session_cache_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_session_cache_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: store the server session-cache mode (no bridge)
            ctx.load_value_to_reg(value, "x0")?;                               // store the server session-cache mode argument
            ctx.emitter.instruction("blr x10");                                 // store the server session-cache mode
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_session_cache_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: store the server session-cache mode (no bridge)
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // store the server session-cache mode argument
            ctx.emitter.instruction("call r10");                                // store the server session-cache mode
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_session_cache_size($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_session_cache_size(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_session_cache_size", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_session_cache_size_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_session_cache_size_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: store the server session-cache size (no bridge)
            ctx.load_value_to_reg(value, "x0")?;                               // store the server session-cache size argument
            ctx.emitter.instruction("blr x10");                                 // store the server session-cache size
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_session_cache_size_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: store the server session-cache size (no bridge)
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // store the server session-cache size argument
            ctx.emitter.instruction("call r10");                                // store the server session-cache size
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_session_timeout($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_session_timeout(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_session_timeout", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_session_timeout_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_session_timeout_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: store the server session timeout (no bridge)
            ctx.load_value_to_reg(value, "x0")?;                               // store the server session timeout argument
            ctx.emitter.instruction("blr x10");                                 // store the server session timeout
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_session_timeout_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: store the server session timeout (no bridge)
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // store the server session timeout argument
            ctx.emitter.instruction("call r10");                                // store the server session timeout
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_num_tickets($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_num_tickets(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_num_tickets", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_num_tickets_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_num_tickets_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: store the server ticket count (no bridge)
            ctx.load_value_to_reg(value, "x0")?;                               // store the server ticket count argument
            ctx.emitter.instruction("blr x10");                                 // store the server ticket count
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_num_tickets_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: store the server ticket count (no bridge)
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // store the server ticket count argument
            ctx.emitter.instruction("call r10");                                // store the server ticket count
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_no_ticket($value)` through the published bridge slot.
pub(crate) fn lower_tls_set_no_ticket(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_no_ticket", 1)?;
    let value = expect_operand(inst, 0)?;
    let skip = ctx.next_label("tls_set_no_ticket_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_no_ticket_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: store the server ticket switch (no bridge)
            ctx.load_value_to_reg(value, "x0")?;                               // store the server ticket switch argument
            ctx.emitter.instruction("blr x10");                                 // store the server ticket switch
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_no_ticket_fn", 0);
            ctx.emitter.instruction("test r10, r10");                           // no TLS bridge: store the server ticket switch (no bridge)
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(value, "rdi")?;                              // store the server ticket switch argument
            ctx.emitter.instruction("call r10");                                // store the server ticket switch
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_tls_set_session_new_cb($descriptor, $adapter)` through the
/// published bridge slot.
pub(crate) fn lower_tls_set_session_new_cb(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    ensure_arg_count(inst, "__elephc_tls_set_session_new_cb", 2)?;
    let descriptor = expect_operand(inst, 0)?;
    let adapter = expect_operand(inst, 1)?;
    let skip = ctx.next_label("tls_set_session_new_cb_done");
    match ctx.emitter.target.arch {
        crate::codegen::platform::Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", "_elephc_tls_set_session_new_cb_fn", 0);
            ctx.emitter.instruction(&format!("cbz x10, {skip}"));               // no TLS bridge: leave the global unset
            ctx.load_value_to_reg(descriptor, "x0")?;                          // descriptor argument
            ctx.load_value_to_reg(adapter, "x1")?;                             // adapter address argument
            ctx.emitter.instruction("blr x10");                                 // install/clear the bridge callback
        }
        crate::codegen::platform::Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", "_elephc_tls_set_session_new_cb_fn", 0);
            ctx.emitter.instruction(&format!("test r10, r10"));                 // no TLS bridge: leave the global unset
            ctx.emitter.instruction(&format!("jz {skip}"));                     // skip the bridge call
            ctx.load_value_to_reg(descriptor, "rdi")?;                         // descriptor argument
            ctx.load_value_to_reg(adapter, "rsi")?;                            // adapter address argument
            ctx.emitter.instruction("call r10");                                // install/clear the bridge callback
        }
    }
    ctx.emitter.label(&skip);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        0x7fff_ffff_ffff_fffe,
    );
    store_if_result(ctx, inst)
}

/// Rejects an unexpected operand count with a codegen IR error.
fn ensure_arg_count(inst: &Instruction, name: &str, expected: usize) -> Result<()> {
    if inst.operands.len() == expected {
        return Ok(());
    }
    Err(crate::codegen::CodegenIrError::invalid_module(format!(
        "{name} expected {expected} args, got {}",
        inst.operands.len()
    )))
}
