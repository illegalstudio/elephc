//! Purpose:
//! Routes typed EIR runtime-function IDs to bounded backend implementation groups.
//!
//! Called from:
//! - `crate::lower_inst::runtime_calls` for typed runtime operations.
//!
//! Key details:
//! - No PHP-name lookup participates in backend dispatch.
//! - Group files keep dispatch bounded while reusing the target-aware emitters.

use crate::context::FunctionContext;
use crate::{CodegenIrError, Result};
use elephc_ir::{RuntimeFnId, Instruction};

pub mod group_00;
pub mod group_01;
pub mod group_02;
pub mod group_03;
pub mod group_04;
pub mod group_05;
pub mod group_06;
pub mod group_07;
pub mod group_08;
pub mod group_09;
pub mod group_10;
pub mod group_11;
pub mod group_12;
pub mod group_13;
pub mod group_14;
pub mod group_15;

/// Lowers one typed runtime function through its backend implementation dispatcher.
pub fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    if let Some(result) = group_00::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_01::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_02::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_03::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_04::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_05::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_06::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_07::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_08::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_09::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_10::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_11::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_12::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_13::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_14::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_15::lower(ctx, inst, target) {
        return result;
    }
    Err(CodegenIrError::invalid_module(format!(
        "missing backend dispatch for typed builtin target {}",
        target.as_eir(),
    )))
}
