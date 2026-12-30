//! Purpose:
//! Lowers scoped constant reads that remain dynamic at EIR codegen time.
//! Currently covers enum case singleton loads for Phase 04 parity.
//!
//! Called from:
//! - `crate::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - Enum cases live in global singleton slots that are filled LAZILY, on the first
//!   evaluation of the case, by `crate::enum_singletons`. The load result
//!   is an object pointer, and every read of the same case returns the same one.

use crate::abi;
use elephc_ir::Instruction;

use super::super::context::FunctionContext;
use super::{builtins, expect_data, store_if_result};
use crate::{CodegenIrError, Result};

/// Lowers a scoped enum-case read into the current object pointer result register.
pub fn lower_scoped_constant_get(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let (enum_name, case_name) = scoped_constant_label(ctx, inst)?;
    let class_name = enum_name.to_string();
    let constant_name = case_name.to_string();
    if let Some(enum_info) = ctx.module.enum_infos.get(class_name.as_str()) {
        if enum_info
            .cases
            .iter()
            .any(|case| case.name == constant_name.as_str())
        {
            crate::enum_singletons::emit_lazy_case_load(
                ctx,
                &class_name,
                &constant_name,
            );
            // A case read hands out an OWNED reference, exactly like `cases()` and
            // `from()`/`tryFrom()` already do (see `enums::emit_load_enum_case_singleton`
            // and issue #349). Without this incref the singleton's refcount drifts
            // down by one per read — the consumer's destination acquires the value
            // and then releases the temporary — so a case passed into a typed
            // parameter or returned from a typed function is FREED while its global
            // slot still points at it.
            //
            // That under-retention predates lazy materialization; eager creation
            // merely hid the consequence, because a freed case object's memory was
            // not handed to another case. Lazily, the next case materialized after
            // the free reuses the very block that was released, so both slots end up
            // pointing at ONE object and `E::A === E::B` starts returning true. The
            // failing shape was `f(D::Ascending)` through a typed parameter followed
            // by a `D::Descending` read.
            //
            // Over-retaining is the safe direction here: the case is a
            // process-lifetime singleton owned by its slot, so an extra reference
            // only guarantees what should already be true — it can never be freed.
            abi::emit_incref_if_refcounted(
                ctx.emitter,
                &elephc_types::PhpType::Object(class_name.clone()),
            );
            return store_if_result(ctx, inst);
        }
    }
    if builtins::has_eval_context(ctx) {
        return builtins::lower_eval_class_constant_fetch(ctx, inst, &class_name, &constant_name);
    }
    Err(CodegenIrError::unsupported(format!(
        "scoped constant {}::{}",
        class_name, constant_name
    )))
}

/// Resolves the string immediate `Enum::Case` attached to a scoped constant read.
fn scoped_constant_label<'a>(
    ctx: &'a FunctionContext<'_>,
    inst: &Instruction,
) -> Result<(&'a str, &'a str)> {
    let data = expect_data(inst)?;
    let label = ctx
        .module
        .data
        .strings
        .get(data.as_raw() as usize)
        .map(String::as_str)
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?;
    let (enum_name, case_name) = label.rsplit_once("::").ok_or_else(|| {
        CodegenIrError::invalid_module(format!("invalid scoped constant label '{}'", label))
    })?;
    Ok((enum_name.trim_start_matches('\\'), case_name))
}
