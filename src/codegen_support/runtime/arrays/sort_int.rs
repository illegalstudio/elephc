//! Purpose:
//! Emits the `__rt_sort_int` / `__rt_rsort_int` entry points for indexed integer arrays.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The entries only select the direction and hand the array to the shared zend_sort engine
//!   (`__rt_sort_int_zs`, emitted by `float_sort::int_str`), so every element kind orders equal
//!   elements the way php does and no sort here is quadratic.
//! - Input: array pointer in the first argument register. No result value.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;

/// Emits `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending).
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    let direction = abi::int_arg_reg_name(emitter.target, 1);
    abi::emit_load_int_immediate(emitter, direction, i64::from(reverse));
    abi::emit_jump(emitter, "__rt_sort_int_zs");
}
