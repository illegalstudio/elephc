//! Purpose:
//! Emits weak lookup of a PostgreSQL connection in the object inventory.
//!
//! Called from:
//! - EIR lowering for the internal connection lookup.
//!
//! Key details:
//! - The lookup checks the object class on all supported architectures.

use elephc_memoir::values::mixed_boxing;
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
    if let Some(id) = class_id {
        elephc_memoir::object_handles::emit_lookup_object_by_handle_and_class(
            emitter, id, &scan, &hit, &missing,
        );
    }
    match emitter.target.arch {
        Arch::AArch64 => {
            if class_id.is_some() {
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
            if class_id.is_some() {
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
    mixed_boxing::emit_prepared(emitter);
    store_if_result(ctx, inst)
}
