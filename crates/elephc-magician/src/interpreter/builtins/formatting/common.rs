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

/// Converts one eval value to PHP float and returns the scalar payload.
pub(in crate::interpreter) fn eval_float_value(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<f64, EvalStatus> {
    // cast_float always boxes a fresh double cell (runtime tag 2), so the cast
    // result is an owned handle the caller must release — the same contract
    // eval_int_value applies to its cast_int result.
    let cast = values.cast_float(value)?;
    let word = values.raw_value_word(cast);
    let released = values.release(cast);
    word.and_then(|word| released.map(|()| f64::from_bits(word)))
}
