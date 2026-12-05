//! Purpose:
//! Converts between PHP 8.0 resource cells and PostgreSQL backing objects.
//!
//! Called from:
//! - EIR lowering of the legacy PostgreSQL handle operation.
//!
//! Key details:
//! - All aliases share a cell in the request resource inventory.

use super::super::{expect_operand, store_if_result};
use crate::codegen::{abi, context::FunctionContext, platform::Arch, Result};
use crate::ir::Instruction;
use crate::types::PhpType;
use elephc_memoir::{
    ResourceKind, ValueTag, emit_compare_pgsql_object_range, emit_compare_resource_kind,
    emit_compare_value_tag, emit_load_value_tag, layout,
};

/// Operations 11 through 14 pack a PostgreSQL object, zero borrows it back as a
/// PHP value, and minus one invalidates the shared cell after explicit release.
pub(crate) fn lower(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let value = expect_operand(inst, 0)?;
    let operation = expect_operand(inst, 1)?;
    let ty = ctx.value_php_type(value)?;
    let temporary = !matches!(ty.codegen_repr(), PhpType::Mixed);
    let reg = abi::int_result_reg(ctx.emitter);
    ctx.load_value_to_result(operation)?;
    abi::emit_push_reg(ctx.emitter, reg);
    ctx.load_value_to_result(value)?;
    crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &ty);
    let arch = ctx.emitter.target.arch;
    abi::emit_pop_reg(ctx.emitter, if arch == Arch::AArch64 { "x3" } else { "rcx" });
    if temporary {
        abi::emit_push_reg(ctx.emitter, reg);
    }
    let unpack = ctx.next_label("pgsql80_unpack");
    let close = ctx.next_label("pgsql80_close");
    let unchanged = ctx.next_label("pgsql80_passthrough");
    let clone = ctx.next_label("pgsql80_clone");
    let done = ctx.next_label("pgsql80_done");
    let emitter = &mut *ctx.emitter;
    match arch {
        Arch::AArch64 => {
            layout::emit_load_mixed_tag(emitter, "x9", "x0");
            emit_compare_resource_kind(emitter, "x3", ResourceKind::PGSQL_OBJECT_FIRST);
            emitter.instruction(&format!("b.lt {unpack}"));                     // zero unwraps and minus one closes
            emit_compare_resource_kind(emitter, "x3", ResourceKind::PGSQL_OBJECT_LAST);
            emitter.instruction(&format!("b.gt {unchanged}"));                  // preserve an unsupported operation's input
            emit_compare_value_tag(emitter, "x9", ValueTag::OBJECT);
            emitter.instruction(&format!("b.ne {unchanged}"));                  // preserve false and scalar return alternatives
            layout::emit_load_mixed_low(emitter, "x1", "x0");
            emitter.instruction("mov x2, x3");                                  // set the resource subtype
            emit_load_value_tag(emitter, "x0", ValueTag::RESOURCE);
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("b {done}"));                          // return the canonical owned box
            emitter.label(&unpack);
            emit_compare_value_tag(emitter, "x9", ValueTag::RESOURCE);
            emitter.instruction(&format!("b.ne {unchanged}"));                  // other values keep their ordinary PHP type
            layout::emit_load_mixed_high(emitter, "x10", "x0");
            emit_compare_pgsql_object_range(emitter, "x10", "x10");
            emitter.instruction(&format!("b.hi {unchanged}"));                  // leave stream and other extension resources alone
            layout::emit_load_mixed_low(emitter, "x1", "x0");
            emitter.instruction(&format!("tbnz x1, #63, {unchanged}"));         // closed handles never dereference their negative id
            emitter.instruction(&format!("cbnz x3, {close}"));                  // invalidate after the native close
            emit_load_value_tag(emitter, "x0", ValueTag::OBJECT);
            emitter.instruction("mov x2, #0");                                  // object cells have no high payload
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("b {done}"));                          // return the backing object
            emitter.label(&close);
            abi::emit_push_reg(emitter, "x0");
            emitter.instruction("mov x0, x1");                                  // resolve the resource ID from its object identity
        }
        Arch::X86_64 => {
            layout::emit_load_mixed_tag(emitter, "r9", "rax");
            emit_compare_resource_kind(emitter, "rcx", ResourceKind::PGSQL_OBJECT_FIRST);
            emitter.instruction(&format!("jl {unpack}"));                       // zero unwraps and minus one closes
            emit_compare_resource_kind(emitter, "rcx", ResourceKind::PGSQL_OBJECT_LAST);
            emitter.instruction(&format!("jg {unchanged}"));                    // preserve unsupported operations
            emit_compare_value_tag(emitter, "r9", ValueTag::OBJECT);
            emitter.instruction(&format!("jne {unchanged}"));                   // scalar return alternatives pass through
            layout::emit_load_mixed_low(emitter, "rdi", "rax");
            emitter.instruction("mov rsi, rcx");                                // resource subtype
            emit_load_value_tag(emitter, "rax", ValueTag::RESOURCE);
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("jmp {done}"));                        // return the canonical box
            emitter.label(&unpack);
            emit_compare_value_tag(emitter, "r9", ValueTag::RESOURCE);
            emitter.instruction(&format!("jne {unchanged}"));                   // other values keep their PHP type
            layout::emit_load_mixed_high(emitter, "r10", "rax");
            emit_compare_pgsql_object_range(emitter, "r10", "r10");
            emitter.instruction(&format!("ja {unchanged}"));                    // leave other resources alone
            layout::emit_load_mixed_low(emitter, "rdi", "rax");
            emitter.instruction("test rdi, rdi");                               // inspect the sign of the payload
            emitter.instruction(&format!("js {unchanged}"));                    // never dereference a closed handle
            emitter.instruction("test rcx, rcx");                               // zero is the unwrap operation
            emitter.instruction(&format!("jnz {close}"));                       // invalidate after the native close
            emit_load_value_tag(emitter, "rax", ValueTag::OBJECT);
            emitter.instruction("xor esi, esi");                                // object cells have no high payload
            abi::emit_call_label(emitter, "__rt_mixed_from_value");
            emitter.instruction(&format!("jmp {done}"));                        // return the backing object
            emitter.label(&close);
            abi::emit_push_reg(emitter, "rax");
            emitter.instruction("mov rax, rdi");                                // resolve resource ID from object identity
        }
    }
    super::resource_handles::emit_resource_release_sentinel(emitter);
    abi::emit_call_label(emitter, "__rt_decref_any");
    // The invalidation result is deliberately PHP null.
    match arch {
        Arch::AArch64 => {
            emit_load_value_tag(emitter, "x0", ValueTag::NULL);
            emitter.instruction("mov x1, #0");                                  // clear low payload
            emitter.instruction("mov x2, #0");                                  // clear high payload
        }
        Arch::X86_64 => {
            emit_load_value_tag(emitter, "rax", ValueTag::NULL);
            emitter.instruction("xor edi, edi");                                // clear low payload
            emitter.instruction("xor esi, esi");                                // clear high payload
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::emit_jump(emitter, &done);
    emitter.label(&unchanged);
    // Return a separate box even for scalar overloads, so the caller may release
    // its input pin as soon as this call finishes. Foreign resources retain their
    // canonical cell inside a nested Mixed value and keep their original identity.
    match arch {
        Arch::AArch64 => {
            emit_compare_value_tag(emitter, "x9", ValueTag::RESOURCE);
            emitter.instruction(&format!("b.ne {clone}"));                      // clone all other argument types normally
            emitter.instruction("mov x1, x0");                                  // retain the original resource cell as the child
            emit_load_value_tag(emitter, "x0", ValueTag::MIXED);
            emitter.instruction("mov x2, #0");                                  // nested cells have no high payload
        }
        Arch::X86_64 => {
            emit_compare_value_tag(emitter, "r9", ValueTag::RESOURCE);
            emitter.instruction(&format!("jne {clone}"));                       // clone all other argument types normally
            emitter.instruction("mov rdi, rax");                                // retain the original resource cell as the child
            emit_load_value_tag(emitter, "rax", ValueTag::MIXED);
            emitter.instruction("xor esi, esi");                                // nested cells have no high payload
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::emit_jump(emitter, &done);
    emitter.label(&clone);
    abi::emit_call_label(emitter, "__rt_mixed_clone");
    emitter.label(&done);
    if temporary {
        abi::emit_push_reg(emitter, reg);
        match arch {
            Arch::AArch64 => emitter.instruction("ldr x0, [sp, #16]"),          // reload throwaway argument box
            Arch::X86_64 => emitter.instruction("mov rax, QWORD PTR [rsp + 16]"),// reload throwaway argument box
        }
        abi::emit_call_label(emitter, "__rt_decref_any");
        abi::emit_pop_reg(emitter, reg);
        abi::emit_pop_reg(emitter, if arch == Arch::AArch64 { "x9" } else { "r10" });
    }
    store_if_result(ctx, inst)
}
