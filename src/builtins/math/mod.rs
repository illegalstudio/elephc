//! Purpose:
//! Groups all `math`-area builtin homes into this module so the registry can
//! collect them in one place. Each submodule declares exactly one builtin via
//! `builtin!` and provides its lowering hook.
//!
//! Called from:
//! - `crate::builtins` (`mod math;` in `src/builtins/mod.rs`).
//!
//! Key details:
//! - Add `pub mod <name>;` here for every new math builtin home.
//! - Pure-data builtins (no `check` hook) rely on the registry common path to
//!   infer each argument and enforce arity before falling back to the declared
//!   `returns` type.
//! - Builtins with argument-type-dependent returns (`abs`, `clamp`, `min`, `max`)
//!   supply a `check` hook that computes the precise return type.
//! - `min_max_array_element_type()` is the one shared helper here: `min` and `max`
//!   accept the same single-array form, so both home files delegate to it.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

mod min_max_gmp;

pub mod __elephc_bcnumber_add;
pub mod __elephc_bcnumber_ceil;
pub mod __elephc_bcnumber_comp;
pub mod __elephc_bcnumber_create;
pub mod __elephc_bcnumber_div;
pub mod __elephc_bcnumber_divmod;
pub mod __elephc_bcnumber_floor;
pub mod __elephc_bcnumber_mod;
pub mod __elephc_bcnumber_mul;
pub mod __elephc_bcnumber_pow;
pub mod __elephc_bcnumber_powmod;
pub mod __elephc_bcnumber_round;
pub mod __elephc_bcnumber_sqrt;
pub mod __elephc_bcnumber_sub;
pub mod abs;
pub mod acos;
pub mod acosh;
pub mod asin;
pub mod asinh;
pub mod atan;
pub mod atan2;
pub mod atanh;
pub mod base_convert;
pub mod bcadd;
pub mod bcceil;
pub mod bccomp;
pub mod bcdiv;
pub mod bcdivmod;
pub mod bcfloor;
pub mod bcmod;
pub mod bcmul;
pub mod bcpow;
pub mod bcpowmod;
pub mod bcround;
pub mod bcscale;
pub mod bcsqrt;
pub mod bcsub;
pub mod bindec;
pub mod ceil;
pub mod clamp;
pub mod cos;
pub mod cosh;
pub mod decbin;
pub mod dechex;
pub mod decoct;
pub mod deg2rad;
pub mod exp;
pub mod expm1;
pub mod fdiv;
pub mod floor;
pub mod fmod;
pub mod fpow;
pub mod hexdec;
pub mod hypot;
pub mod intdiv;
pub mod log;
pub mod log10;
pub mod log1p;
pub mod log2;
pub mod max;
pub mod min;
pub mod mt_rand;
pub mod octdec;
pub mod pi;
pub mod pow;
pub mod rad2deg;
pub mod rand;
pub mod random_int;
pub mod round;
pub mod sin;
pub mod sinh;
pub mod sqrt;
pub mod tan;
pub mod tanh;

/// Resolves the result type of the single-argument `min()` / `max()` form.
///
/// PHP's one-argument form takes an array and returns one of its elements, so the
/// call's result type is the array's element type. A non-array argument is PHP's
/// `min(): Argument #1 ($value) must be of type array, <type> given` TypeError;
/// elephc reports it at compile time because the argument type is already known.
pub(crate) fn min_max_array_element_type(
    cx: &mut BuiltinCheckCtx,
    name: &str,
) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    match ty {
        PhpType::Array(element) => Ok(*element),
        PhpType::AssocArray { value, .. } => Ok(*value),
        // A bare `array` reaches the runtime as the `array<mixed>` list of its values
        // (`BuiltinArgumentLowering::BareArrayValues`), so its element type is `mixed`.
        other if other.is_php_array() => Ok(PhpType::Mixed),
        // A runtime-typed argument is checked where the call runs.
        other if may_hold_array(&other) => Ok(PhpType::Mixed),
        other => Err(CompileError::new(
            cx.span,
            &format!(
                "{}(): Argument #1 ($value) must be of type array, {} given",
                name, other
            ),
        )),
    }
}

/// Returns whether a value of this type may be an array at run time.
fn may_hold_array(ty: &PhpType) -> bool {
    match ty {
        PhpType::Mixed | PhpType::Array(_) | PhpType::AssocArray { .. } => true,
        PhpType::Union(members) => members.iter().any(may_hold_array),
        other => other.is_php_array(),
    }
}
