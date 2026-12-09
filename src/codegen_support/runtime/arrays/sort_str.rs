//! Purpose:
//! Emits the `__rt_sort_str` / `__rt_rsort_str` entry points for indexed string arrays.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - String arrays use 16-byte payload slots (`[ptr:8][len:8]`). The entries select the direction
//!   and hand the array to `__rt_sort_str_zs` (emitted by `float_sort::int_str`), which orders the
//!   slots with the shared zend_sort engine and php's string comparison.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;

/// Emits `__rt_sort_str` (ascending) or `__rt_rsort_str` (descending).
/// Input: first argument register = array pointer.
pub fn emit_sort_str(emitter: &mut Emitter, reverse: bool) {
    // The plain entries order by php's string comparison (`sort()`); the `_bytes` entries order by
    // raw bytes, which is how `scandir()` and `glob()` order names.
    for (label, target) in [
        (if reverse { "__rt_rsort_str" } else { "__rt_sort_str" }, "__rt_sort_str_zs"),
        (
            if reverse { "__rt_rsort_str_bytes" } else { "__rt_sort_str_bytes" },
            "__rt_sort_str_bytes_zs",
        ),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {} ---", label));
        emitter.label_global(label);
        let direction = abi::int_arg_reg_name(emitter.target, 1);
        abi::emit_load_int_immediate(emitter, direction, i64::from(reverse));
        abi::emit_jump(emitter, target);
    }
}
