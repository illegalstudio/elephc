//! Purpose:
//! Emits weak lookup of a PostgreSQL connection in the object inventory.
//!
//! Called from:
//! - EIR lowering for the internal connection lookup.
//!
//! Key details:
//! - The lookup checks the object class on all supported architectures.

use super::super::{expect_operand, store_if_result};
use crate::codegen::{abi, context::FunctionContext, platform::Arch, Result};
use crate::ir::Instruction;

/// Finds a connection by PHP handle. A reclaimed handle returns null, and the caller
/// also checks the monotonic libpq bridge key before accepting a reused PHP handle.
pub(crate) fn lower(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let handle = expect_operand(inst, 0)?;
    ctx.load_value_to_result(handle)?;
    let class_name = if ctx.module.required_runtime_features.pgsql_legacy_resources {
        "__ElephcPg80\\Connection"
    } else {
        "PgSql\\Connection"
    };
    let class_id = ctx.module.class_infos.get(class_name).map(|class| class.class_id);
    let scan = ctx.next_label("pg_weak_scan");
    let hit = ctx.next_label("pg_weak_hit");
    let missing = ctx.next_label("pg_weak_missing");
    let boxed = ctx.next_label("pg_weak_box");
    let emitter = &mut *ctx.emitter;
    match emitter.target.arch {
        Arch::AArch64 => {
            if let Some(id) = class_id {
                emitter.instruction(&format!("cbz x0, {missing}"));             // zero never names a live PHP object
                abi::emit_load_symbol_to_reg(emitter, "x10", "_heap_off", 0);
                abi::emit_symbol_address(emitter, "x9", "_obj_handle_index");
                abi::emit_symbol_address(emitter, "x14", "_heap_buf");
                emitter.instruction("mov x11, #16");                            // the first payload follows its 16-byte header
                emitter.label(&scan);
                emitter.instruction("cmp x11, x10");                            // stop before reading beyond the current heap
                emitter.instruction(&format!("b.hs {missing}"));                // the handle is no longer live
                emitter.instruction("add x1, x14, x11");                        // payloads start on either half of a 16-byte granule
                emitter.instruction("lsr x12, x11, #4");                        // translate this exact payload offset to its handle slot
                emitter.instruction("ldr w12, [x9, x12, lsl #2]");              // read the recorded handle or zero
                emitter.instruction("cmp x12, x0");                             // require the captured object identifier
                emitter.instruction(&format!("b.eq {hit}"));                    // check the class of this incarnation
                emitter.instruction("ldur w12, [x1, #-16]");                    // the allocator header records the payload size
                emitter.instruction("add x11, x11, x12");                       // walk to the following allocation
                emitter.instruction("add x11, x11, #16");                       // skip its uniform header
                abi::emit_jump(emitter, &scan);
                emitter.label(&hit);
                emitter.instruction("ldr x12, [x1]");                           // read its actual class ID
                abi::emit_load_int_immediate(emitter, "x13", id as i64);
                emitter.instruction("cmp x12, x13");                            // refuse a recycled handle of another class
                emitter.instruction(&format!("b.ne {missing}"));                // unrelated objects are invisible to the cache
                emitter.instruction("mov x0, #6");                              // return a separately owned object box
                abi::emit_jump(emitter, &boxed);
            }
            emitter.label(&missing);
            emitter.instruction("mov x0, #8");                                  // missing connections use PHP null
            emitter.instruction("mov x1, #0");                                  // null has no low payload
            emitter.label(&boxed);
            emitter.instruction("mov x2, #0");                                  // neither object nor null has a high payload
        }
        Arch::X86_64 => {
            if let Some(id) = class_id {
                emitter.instruction("test rax, rax");                           // zero never names a live PHP object
                emitter.instruction(&format!("jz {missing}"));                  // reject it without reading the inventory
                abi::emit_symbol_address(emitter, "r9", "_obj_handle_index");
                abi::emit_load_symbol_to_reg(emitter, "r10", "_heap_off", 0);
                abi::emit_symbol_address(emitter, "r8", "_heap_buf");
                emitter.instruction("mov r11d, 16");                            // the first payload follows its 16-byte header
                emitter.label(&scan);
                emitter.instruction("cmp r11, r10");                            // stop before reading beyond the current heap
                emitter.instruction(&format!("jae {missing}"));                 // the handle is no longer live
                emitter.instruction("lea rdi, [r8 + r11]");                     // reconstruct the exact payload of this allocation
                emitter.instruction("mov rdx, r11");                            // keep the exact offset while indexing the side table
                emitter.instruction("shr rdx, 4");                              // one handle slot covers a 16-byte granule
                emitter.instruction("mov edx, DWORD PTR [r9 + rdx*4]");         // read the recorded handle or zero
                emitter.instruction("cmp rdx, rax");                            // require the captured object identifier
                emitter.instruction(&format!("je {hit}"));                      // check the class of this incarnation
                emitter.instruction("mov edx, DWORD PTR [rdi - 16]");           // the allocator header records the payload size
                emitter.instruction("lea r11, [r11 + rdx + 16]");               // walk to the following allocation's payload
                abi::emit_jump(emitter, &scan);
                emitter.label(&hit);
                abi::emit_load_int_immediate(emitter, "r10", id as i64);
                emitter.instruction("cmp QWORD PTR [rdi], r10");                // refuse a recycled handle of another class
                emitter.instruction(&format!("jne {missing}"));                 // unrelated objects are invisible to the cache
                emitter.instruction("mov eax, 6");                              // return a separately owned object box
                abi::emit_jump(emitter, &boxed);
            }
            emitter.label(&missing);
            emitter.instruction("mov eax, 8");                                  // missing connections use PHP null
            emitter.instruction("xor edi, edi");                                // null has no low payload
            emitter.label(&boxed);
            emitter.instruction("xor esi, esi");                                // neither object nor null has a high payload
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    store_if_result(ctx, inst)
}
