//! Purpose:
//! Groups all `array`-area builtin homes into this module so the registry can
//! collect them in one place. Each submodule declares exactly one builtin via
//! `builtin!` and provides its checker contract and typed runtime target.
//!
//! Called from:
//! - `crate::builtins` (`mod array;` in `src/builtins/mod.rs`).
//!
//! Key details:
//! - Add `pub mod <name>;` here for every new array builtin home.
//! - Most array builtins need a `check` hook because their return type depends
//!   on the inferred argument type (e.g. `array_keys` over an indexed vs assoc
//!   array). The `builtin!` `returns:` field is only consulted when no hook is
//!   present.

pub mod array_all;
pub mod array_any;
pub mod array_change_key_case;
pub mod array_chunk;
pub mod array_column;
pub mod array_combine;
pub mod array_count_values;
pub mod array_diff;
pub mod array_diff_assoc;
pub mod array_diff_key;
pub mod array_diff_uassoc;
pub mod array_diff_ukey;
pub mod array_fill;
pub mod array_fill_keys;
pub mod array_filter;
pub mod array_find;
pub mod array_find_key;
pub mod array_first;
pub mod array_flip;
pub mod array_intersect;
pub mod array_intersect_assoc;
pub mod array_intersect_key;
pub mod array_intersect_uassoc;
pub mod array_intersect_ukey;
pub mod array_is_list;
pub mod array_key_exists;
pub mod array_key_first;
pub mod array_key_last;
pub mod array_keys;
pub mod array_last;
pub mod array_map;
pub mod array_merge;
pub mod array_merge_recursive;
pub mod array_multisort;
pub mod array_pad;
pub mod array_pop;
pub mod array_product;
pub mod array_push;
pub mod array_rand;
pub mod array_reduce;
pub mod array_replace;
pub mod array_replace_recursive;
pub mod array_reverse;
pub mod array_search;
pub mod array_shift;
pub mod array_slice;
pub mod array_splice;
pub mod array_sum;
pub mod array_udiff;
pub mod array_udiff_assoc;
pub mod array_udiff_uassoc;
pub mod array_uintersect;
pub mod array_uintersect_assoc;
pub mod array_uintersect_uassoc;
pub mod array_unique;
pub mod array_unshift;
pub mod array_values;
pub mod array_walk;
pub mod array_walk_recursive;
pub mod arsort;
pub mod asort;
pub mod count;
pub mod current;
pub mod end;
pub mod in_array;
pub mod internal_pointer;
pub mod key;
pub mod key_exists;
mod key_sort;
mod predicate;
pub mod krsort;
pub mod ksort;
pub mod natcasesort;
pub mod natsort;
pub mod next;
pub mod pos;
pub mod prev;
pub mod range;
pub mod reset;
pub mod rsort;
mod set_comparator;
pub mod shuffle;
pub mod sizeof;
pub mod sort;
pub mod uasort;
pub mod uksort;
pub mod usort;

/// Returns the result type of a key-preserving set operation on a boxed PHP `array`.
///
/// Only run time knows whether the first operand is a list or a hash, so the result is a hash
/// whose keys and values are both `mixed`.
fn boxed_first_operand_result() -> crate::types::PhpType {
    crate::types::PhpType::AssocArray {
        key: Box::new(crate::types::PhpType::Mixed),
        value: Box::new(crate::types::PhpType::Mixed),
    }
}
