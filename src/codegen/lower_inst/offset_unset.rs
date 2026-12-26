//! Purpose:
//! Removes offsets from boxed PHP arrays without renumbering surviving keys.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction` for `Op::OffsetUnset`.
//!
//! Key details:
//! - EIR publishes a detached cell before this lowering promotes and publishes its unique hash.
//! - Destructors can throw or replace the array; no receiver writeback follows value release.

use crate::codegen::{abi, CodegenIrError, Result};
use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::ir::Instruction;
use crate::types::PhpType;

use super::{expect_operand, hashes};

/// Promotes a rooted array cell to sparse storage, then removes the key from its installed hash.
pub(super) fn lower_offset_unset(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    // `unset($cell[$key])` shares the runtime dispatch of `mixed_array_unset`: it peels
    // reference/nested wrappers, promotes packed arrays to sparse hash storage, refuses
    // non-array receivers with php's error, and routes ArrayAccess objects to offsetUnset.
    super::arrays::lower_mixed_array_unset(ctx, inst)
}
