//! Purpose:
//! Shared scalar formatting coercions used by formatting-related eval builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins::formatting` number-format and printf helpers.
//!
//! Key details:
//! - Float conversion delegates to runtime coercion first, then reads the IEEE 754
//!   payload of the float cell. Going through the PHP string form instead would keep only
//!   `precision` (14) significant digits and report PHP 8.5's NAN-to-string warning.

use super::super::super::*;
use super::super::collection_builder::with_collection_cells;

/// Converts one eval value to PHP float and returns the scalar payload.
pub(in crate::interpreter) fn eval_float_value(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<f64, EvalStatus> {
    with_collection_cells(values, |values, owners| {
        let float = owners.stage(values.cast_float(value)?);
        values.raw_value_word(float.borrowed()).map(f64::from_bits)
    })
}
