//! Purpose:
//! Lowers the five internal resource helpers the injected proc prelude composes:
//! `__elephc_resource_payload`, `__elephc_resource_kind`, `__elephc_resource_close`,
//! `__elephc_proc_resource` and `__elephc_fd_stream`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions::group_15`.
//!
//! Key details:
//! - A resource is a tag-9 Mixed cell: low word = native payload, high word = kind.
//!   The two readers answer -1 for anything that is not a resource, so the prelude can
//!   raise php-src's own TypeError texts in PHP.
//! - A process resource is kind 15 (`ResourceKind::PROCESS`), which `__rt_resource_type_name`
//!   reports as `process`. Its scope-exit destructor in `__rt_mixed_free_deep` calls
//!   `elephc_proc_release` through a runtime slot that `__elephc_proc_resource` publishes,
//!   like php-src's `proc_open_rsrc_dtor`: the pipes are released and the child is reaped
//!   with `WNOHANG`.
//! - `__elephc_resource_close` stamps the same `-id` closed sentinel an explicit
//!   `fclose()` writes, without touching the native handle, and is a no-op for a value
//!   that is not an open resource.

use super::*;
use crate::ir::{ResourceCleanupKind, RuntimeFnId};
use elephc_memoir::values::mixed_free_deep::PROC_RELEASE;
use elephc_memoir::{ResourceKind, ValueTag};

/// Uses the same process kind as the runtime's feature selection.
const PROCESS_CLEANUP_KIND: ResourceCleanupKind =
    match RuntimeFnId::ElephcProcResource.resource_cleanup_kind() {
        Some(kind) => kind,
        None => panic!("a boxed process must declare its cleanup kind"),
    };

/// Which word of a boxed resource a reader returns.
#[derive(Clone, Copy)]
enum ResourceWord {
    /// The low payload word (descriptor, process id, or `-id` once closed).
    Payload,
    /// The high kind word.
    Kind,
}

/// Lowers `__elephc_resource_payload($value)`.
pub(crate) fn lower_elephc_resource_payload(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_resource_word(ctx, inst, "__elephc_resource_payload", ResourceWord::Payload)
}

/// Lowers `__elephc_resource_kind($value)`.
pub(crate) fn lower_elephc_resource_kind(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    lower_resource_word(ctx, inst, "__elephc_resource_kind", ResourceWord::Kind)
}

/// Reads one word of a boxed resource into the integer result, or -1 for a non-resource.
///
/// An unboxed `Resource`-typed operand is a bare native stream descriptor, so its payload
/// is the value itself and its kind is 1 (plain stream descriptor).
fn lower_resource_word(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    name: &str,
    word: ResourceWord,
) -> Result<()> {
    super::super::ensure_arg_count(inst, name, 1)?;
    let value = expect_operand(inst, 0)?;
    let result = abi::int_result_reg(ctx.emitter);
    match ctx.raw_value_php_type(value)? {
        PhpType::Resource(_) => match word {
            ResourceWord::Payload => {
                ctx.load_value_to_result(value)?;
            }
            ResourceWord::Kind => elephc_memoir::emit_load_resource_kind(ctx.emitter, result, ResourceKind::STREAM),
        },
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(value)?;
            emit_unboxed_resource_word(ctx, word);
        }
        _ => abi::emit_load_int_immediate(ctx.emitter, result, -1),
    }
    store_if_result(ctx, inst)
}

/// Unboxes the Mixed cell in the integer result register and keeps the selected word of
/// a tag-9 payload, or -1 for any other tag.
fn emit_unboxed_resource_word(ctx: &mut FunctionContext<'_>, word: ResourceWord) {
    let not_resource = ctx.next_label("resource_word_not_resource");
    let done = ctx.next_label("resource_word_done");
    // -- unbox the Mixed cell into tag + payload words --
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match (ctx.emitter.target.arch, word) {
        (Arch::AArch64, _) => {
            // -- keep the selected word of a resource cell, or answer -1 --
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "x0", ValueTag::RESOURCE); // is the boxed value a resource?
            ctx.emitter.instruction(&format!("b.ne {not_resource}"));           // anything else answers -1
            match word {
                ResourceWord::Payload => ctx.emitter.instruction("mov x0, x1"), // return the native payload low word
                ResourceWord::Kind => ctx.emitter.instruction("mov x0, x2"),    // return the resource kind high word
            }
            ctx.emitter.instruction(&format!("b {done}"));                      // skip the non-resource answer
            ctx.emitter.label(&not_resource);
            ctx.emitter.instruction("mov x0, #-1");                             // -1 marks a value that is not a resource
        }
        (Arch::X86_64, _) => {
            // -- keep the selected word of a resource cell, or answer -1 --
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "rax", ValueTag::RESOURCE); // is the boxed value a resource?
            ctx.emitter.instruction(&format!("jne {not_resource}"));            // anything else answers -1
            match word {
                ResourceWord::Payload => ctx.emitter.instruction("mov rax, rdi"), // return the native payload low word
                ResourceWord::Kind => ctx.emitter.instruction("mov rax, rdx"),  // return the resource kind high word
            }
            ctx.emitter.instruction(&format!("jmp {done}"));                    // skip the non-resource answer
            ctx.emitter.label(&not_resource);
            ctx.emitter.instruction("mov rax, -1");                             // -1 marks a value that is not a resource
        }
    }
    ctx.emitter.label(&done);
}

/// Lowers `__elephc_resource_close($resource)`: stamps the closed sentinel into an open
/// resource's Mixed cell so every alias reads as closed (`Unknown`), and does nothing for
/// an unboxed handle, a non-resource, or an already closed resource.
pub(crate) fn lower_elephc_resource_close(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_resource_close", 1)?;
    let value = expect_operand(inst, 0)?;
    if !capture_resource_box_for_release(ctx, value)? {
        return store_if_result(ctx, inst);
    }
    let skip = ctx.next_label("resource_close_skip");
    let done = ctx.next_label("resource_close_done");
    // -- unbox the cell and skip anything that is not an open resource --
    ctx.load_value_to_result(value)?;
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "x0", ValueTag::RESOURCE); // only a resource cell can be closed
            ctx.emitter.instruction(&format!("b.ne {skip}"));                   // leave every other value untouched
            ctx.emitter.instruction(&format!("tbnz x1, #63, {skip}"));          // a negative payload is already closed
            ctx.emitter.instruction("mov x0, x1");                              // the sentinel helper keys the id on the payload
        }
        Arch::X86_64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "rax", ValueTag::RESOURCE); // only a resource cell can be closed
            ctx.emitter.instruction(&format!("jne {skip}"));                    // leave every other value untouched
            ctx.emitter.instruction("test rdi, rdi");                           // inspect the payload sign
            ctx.emitter.instruction(&format!("js {skip}"));                     // a negative payload is already closed
            ctx.emitter.instruction("mov rax, rdi");                            // the sentinel helper keys the id on the payload
        }
    }
    // -- stamp the closed sentinel into the resource cell --
    emit_resource_release_sentinel(ctx.emitter);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            // -- join the paths, dropping the stash slot on the skip path --
            ctx.emitter.instruction(&format!("b {done}"));                      // the sentinel already released the stash slot
            ctx.emitter.label(&skip);
            ctx.emitter.instruction("add sp, sp, #16");                         // release the unused stash slot
        }
        Arch::X86_64 => {
            // -- join the paths, dropping the stash slot on the skip path --
            ctx.emitter.instruction(&format!("jmp {done}"));                    // the sentinel already released the stash slot
            ctx.emitter.label(&skip);
            ctx.emitter.instruction("add rsp, 16");                             // release the unused stash slot
        }
    }
    ctx.emitter.label(&done);
    store_if_result(ctx, inst)
}

/// Lowers `__elephc_proc_resource($process)`: boxes a bridge process id as a process
/// resource with a fresh PHP resource id, or `false` for a negative id.
pub(crate) fn lower_elephc_proc_resource(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_proc_resource", 1)?;
    let process = expect_operand(inst, 0)?;
    publish_proc_release(ctx);
    ctx.load_value_to_result(process)?;
    box_resource_payload_or_false_result(ctx, "proc_resource", PROCESS_CLEANUP_KIND.resource_kind());
    store_if_result(ctx, inst)
}

/// Stores `elephc_proc_release`'s address into the runtime slot the process destructor in
/// `__rt_mixed_free_deep` calls, so a process dropped without `proc_close()` is released.
/// Emitted before the operand is loaded, since it clobbers scratch registers.
fn publish_proc_release(ctx: &mut FunctionContext<'_>) {
    let entry = ctx.emitter.target.extern_symbol("elephc_proc_release");
    // -- publish elephc_proc_release into the runtime's process destructor slot --
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_extern_symbol_address(ctx.emitter, "x9", &entry);         // load the bridge release entry address through the GOT
            PROC_RELEASE.emit_address(ctx.emitter, "x10");
            ctx.emitter.instruction("str x9, [x10]");                           // publish the elephc-proc release entry into its runtime slot
        }
        Arch::X86_64 => {
            abi::emit_extern_symbol_address(ctx.emitter, "r9", &entry);         // load the bridge release entry address through the GOT
            abi::emit_store_reg_to_symbol(ctx.emitter, "r9", PROC_RELEASE.symbol, 0);
        }
    }
}

/// Lowers `__elephc_fd_stream($fd)`: boxes a native descriptor as an ordinary kind-1
/// stream resource (closed at scope exit like any `fopen()` stream), or `false` for -1.
pub(crate) fn lower_elephc_fd_stream(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::super::ensure_arg_count(inst, "__elephc_fd_stream", 1)?;
    let fd = expect_operand(inst, 0)?;
    ctx.load_value_to_result(fd)?;
    box_stream_fd_or_false_result(ctx, "fd_stream");
    store_if_result(ctx, inst)
}
