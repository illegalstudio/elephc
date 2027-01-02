//! Purpose:
//! Emits the AArch64 `__rt_extract` container walker and the `__rt_extract_entry` per-element
//! mode logic backing the PHP builtin `extract()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::arrays::extract::emit_extract` for AArch64 targets.
//! - The `extract()` lowering in `codegen::lower_inst::builtins::scope_builtins`.
//!
//! Key details:
//! - The mode matrix mirrors php-src ext/standard/array.c `php_extract_*` exactly: numeric keys
//!   import only under EXTR_PREFIX_ALL / EXTR_PREFIX_INVALID, packed (indexed) containers import
//!   nothing under every other mode, `this` reports php-src's "Cannot re-assign $this" Error as
//!   a -1 count (EXTR_SKIP skips it silently), and `GLOBALS` is skipped under EXTR_OVERWRITE /
//!   EXTR_IF_EXISTS when the name already exists in the scope.
//! - `__rt_extract` reduces every element to a concrete (tag, lo, hi) triple through
//!   `__rt_extract_deref` before `__rt_extract_entry` applies the mode logic, so boxed-Mixed
//!   payloads and reference cells import the value php-src would copy.
//! - EXTR_REFS is accepted and validated but imports by value: aliasing an imported name to the
//!   array element requires the dynamic reference-cell slot machinery, which static slot
//!   analysis does not engage for scope-widened locals (tracked as a follow-up bead).
//! - Imported names are heap copies flagged EVAL_SCOPE_FLAG_NAME_OWNED so the scope destructor
//!   releases them; the scope update path keeps the previous name, so the helper frees its copy
//!   whenever the lookup showed the name already present.
//! - Every imported name ORs its FNV-1a bit (mirroring `eval_scope_name_mask` in
//!   `sync_inventory.rs`) into the caller's reload access-mask slot passed as the sixth
//!   argument, so the caller's masked scope reload writes back only imported names.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;

use super::extract::{
    EVAL_MASK_FNV_OFFSET, EVAL_MASK_FNV_PRIME, EXTR_IF_EXISTS, EXTR_OVERWRITE, EXTR_PREFIX_ALL,
    EXTR_PREFIX_IF_EXISTS, EXTR_PREFIX_INVALID, EXTR_PREFIX_SAME, EXTR_SKIP, FLAG_NAME_OWNED,
    FLAG_OWNED, FLAG_PRESENT, KIND_HASH, KIND_MIXED, KIND_PACKED, TAG_HASH, TAG_NESTED_MIXED,
    TAG_PACKED_ARRAY, TAG_STRING,
};

/// Emits the AArch64 extract() walkers.
pub(super) fn emit_extract_run_aarch64(emitter: &mut Emitter) {
    emit_extract_aarch64(emitter);
    emit_extract_entry_aarch64(emitter);
}

/// Emits the AArch64 `__rt_extract(x0=scope, x1=array, x2=flags, x3=pptr, x4=plen, x5=mask) -> x0=count`.
///
/// `x5` addresses the caller's reload access-mask slot; every imported name ORs its FNV bit
/// into that slot so the caller's masked scope reload writes back only imported names.
///
/// Returns the number of imported variables, or -1 when a `this` key must raise php-src's
/// "Cannot re-assign $this" Error (the caller throws after reloading the scope).
fn emit_extract_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract ---");
    emitter.label_global("__rt_extract");
    // -- frame: descriptor [0..72), loop state [72..128), saved registers [128..224) --
    emitter.instruction("sub sp, sp, #224");
    emitter.instruction("stp x29, x30, [sp, #208]");                             // save frame linkage
    emitter.instruction("add x29, sp, #208");
    emitter.instruction("stp x19, x20, [sp, #128]");                             // preserve scope and container
    emitter.instruction("stp x21, x22, [sp, #144]");                             // preserve flags and prefix pointer
    emitter.instruction("stp x23, x24, [sp, #160]");                             // preserve prefix length and count
    emitter.instruction("stp x25, x26, [sp, #176]");                             // preserve cursor and mode byte
    emitter.instruction("stp x27, x28, [sp, #192]");                             // preserve packed flag and index
    emitter.instruction("mov x19, x0");                                         // keep the scope handle
    emitter.instruction("mov x20, x1");                                         // keep the array argument
    emitter.instruction("mov x21, x2");                                         // keep the full flags word
    emitter.instruction("mov x22, x3");                                         // keep the prefix pointer
    emitter.instruction("mov x23, x4");                                         // keep the prefix length
    emitter.instruction("and x26, x2, #0xff");                                  // isolate the extract mode byte
    emitter.instruction("mov x24, #0");                                         // import count starts at zero
    emitter.instruction("str x5, [sp, #96]");                                   // keep the caller's reload access-mask slot address

    // -- unwrap the array argument into a container pointer plus a packed flag --
    emitter.instruction("mov x0, x20");                                         // probe the array argument's heap kind
    emitter.instruction("bl __rt_heap_kind");
    emitter.instruction(&format!("cmp x0, #{KIND_MIXED}"));                     // a boxed Mixed cell wraps the container
    emitter.instruction("b.eq __rt_extract_unwrap_mixed");
    emitter.instruction(&format!("cmp x0, #{KIND_PACKED}"));                    // a raw packed container is used directly
    emitter.instruction("b.eq __rt_extract_container_packed");
    emitter.instruction(&format!("cmp x0, #{KIND_HASH}"));                      // a raw hash container is used directly
    emitter.instruction("b.eq __rt_extract_container_hash");
    emitter.instruction("b __rt_extract_return_count");                         // anything else imports nothing
    emitter.label("__rt_extract_unwrap_mixed");
    emitter.instruction("mov x0, x20");                                         // unwrap the boxed container
    emitter.instruction("bl __rt_mixed_unbox");
    emitter.instruction(&format!("cmp x0, #{TAG_PACKED_ARRAY}"));               // tag 4 wraps a packed container
    emitter.instruction("b.eq __rt_extract_unwrapped_packed");
    emitter.instruction(&format!("cmp x0, #{TAG_HASH}"));                       // tag 5 wraps a hash container
    emitter.instruction("b.eq __rt_extract_unwrapped_hash");
    emitter.instruction("b __rt_extract_return_count");                         // a mixed non-array imports nothing
    emitter.label("__rt_extract_unwrapped_packed");
    emitter.instruction("mov x20, x1");                                         // the container is the low payload word
    emitter.instruction("b __rt_extract_container_packed");
    emitter.label("__rt_extract_unwrapped_hash");
    emitter.instruction("mov x20, x1");                                         // the container is the low payload word
    emitter.instruction("b __rt_extract_container_hash");
    emitter.label("__rt_extract_container_packed");
    emitter.instruction("mov x27, #1");                                         // mark the container as packed
    emitter.instruction("b __rt_extract_have_container");
    emitter.label("__rt_extract_container_hash");
    emitter.instruction("mov x27, #0");                                         // mark the container as a hash
    emitter.label("__rt_extract_have_container");

    // -- packed containers import only under PREFIX_ALL / PREFIX_INVALID (php-src HT_IS_PACKED) --
    emitter.instruction("cbz x27, __rt_extract_hash_setup");                    // hash containers skip the packed guard
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_ALL}"));
    emitter.instruction("b.eq __rt_extract_packed_setup");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_INVALID}"));
    emitter.instruction("b.ne __rt_extract_return_count");                      // every other mode imports nothing from packed arrays
    emitter.label("__rt_extract_packed_setup");
    emitter.instruction("ldr x9, [x20]");                                       // load the element count
    emitter.instruction("str x9, [sp, #72]");                                   // keep the loop bound
    emitter.instruction("ldr x9, [x20, #16]");                                  // load the element stride
    emitter.instruction("str x9, [sp, #80]");                                   // keep the stride
    emitter.instruction("ldr x9, [x20, #-8]");                                  // load the packed kind word
    emitter.instruction("lsr x9, x9, #8");                                      // shift the value_type lane down
    emitter.instruction("and x9, x9, #0x7f");                                   // isolate the element value_type tag
    emitter.instruction("str x9, [sp, #88]");                                   // keep the value_type tag
    emitter.instruction("mov x28, #0");                                         // element index starts at zero
    emitter.label("__rt_extract_packed_loop");
    emitter.instruction("ldr x9, [sp, #72]");                                   // reload the loop bound
    emitter.instruction("cmp x28, x9");                                         // stop after the final element
    emitter.instruction("b.hs __rt_extract_return_count");
    emitter.instruction("ldr x10, [sp, #80]");                                  // reload the element stride
    emitter.instruction("madd x11, x28, x10, x20");                             // address = container + index * stride
    emitter.instruction("add x11, x11, #24");                                   // skip the packed array header
    emitter.instruction("ldr x9, [sp, #88]");                                   // reload the value_type tag
    emitter.instruction(&format!("cmp x9, #{TAG_NESTED_MIXED}"));               // value_type 7 slots hold boxed cells
    emitter.instruction("b.eq __rt_extract_packed_cell");
    emitter.instruction(&format!("cmp x9, #{TAG_STRING}"));                     // value_type 1 slots hold (ptr, len) pairs
    emitter.instruction("b.eq __rt_extract_packed_string");
    emitter.instruction("ldr x1, [x11]");                                       // raw slots load one payload word
    emitter.instruction("mov x2, #0");                                          // raw slots carry no high word
    emitter.instruction("mov x0, x9");                                          // the value_type tag is the runtime tag
    emitter.instruction("b __rt_extract_packed_deref");
    emitter.label("__rt_extract_packed_string");
    emitter.instruction("ldr x1, [x11]");                                       // load the string pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the string length
    emitter.instruction(&format!("mov x0, #{TAG_STRING}"));                     // the runtime tag is string
    emitter.instruction("b __rt_extract_packed_deref");
    emitter.label("__rt_extract_packed_cell");
    emitter.instruction("ldr x1, [x11]");                                       // load the boxed cell pointer
    emitter.instruction(&format!("mov x0, #{TAG_NESTED_MIXED}"));               // present the slot as a boxed payload
    emitter.instruction("mov x2, #0");
    emitter.label("__rt_extract_packed_deref");
    emitter.instruction("bl __rt_extract_deref");                               // reduce to a concrete (tag, lo, hi)
    emitter.instruction("str x0, [sp, #48]");                                   // descriptor value tag
    emitter.instruction("str x1, [sp, #56]");                                   // descriptor value low word
    emitter.instruction("str x2, [sp, #64]");                                   // descriptor value high word
    emitter.instruction("str x28, [sp, #32]");                                  // descriptor key low word = element index
    emitter.instruction("mov x9, #-1");                                         // integer keys carry the -1 high word
    emitter.instruction("str x9, [sp, #40]");                                   // descriptor key high word
    emitter.instruction("b __rt_extract_call_entry");

    // -- hash containers walk the insertion-order chain --
    emitter.label("__rt_extract_hash_setup");
    emitter.instruction("mov x25, #0");                                         // cursor 0 starts a fresh walk
    emitter.label("__rt_extract_hash_loop");
    emitter.instruction("mov x0, x20");                                         // pass the hash container
    emitter.instruction("mov x1, x25");                                         // pass the resume cursor
    emitter.instruction("bl __rt_hash_iter_next");
    emitter.instruction("cmp x0, #-1");                                         // the done sentinel ends the walk
    emitter.instruction("b.eq __rt_extract_return_count");
    emitter.instruction("mov x25, x0");                                         // keep the next cursor
    emitter.instruction("str x1, [sp, #32]");                                   // descriptor key low word
    emitter.instruction("str x2, [sp, #40]");                                   // descriptor key high word
    emitter.instruction("mov x0, x5");                                          // present the entry value tag
    emitter.instruction("mov x1, x3");                                          // present the entry value low word
    emitter.instruction("mov x2, x4");                                          // present the entry value high word
    emitter.instruction("bl __rt_extract_deref");                               // reduce to a concrete (tag, lo, hi)
    emitter.instruction("str x0, [sp, #48]");                                   // descriptor value tag
    emitter.instruction("str x1, [sp, #56]");                                   // descriptor value low word
    emitter.instruction("str x2, [sp, #64]");                                   // descriptor value high word
    emitter.label("__rt_extract_call_entry");
    emitter.instruction("str x19, [sp, #0]");                                   // descriptor scope handle
    emitter.instruction("str x21, [sp, #8]");                                   // descriptor flags word
    emitter.instruction("str x22, [sp, #16]");                                  // descriptor prefix pointer
    emitter.instruction("str x23, [sp, #24]");                                  // descriptor prefix length
    emitter.instruction("ldr x1, [sp, #96]");                                   // pass the reload access-mask slot address
    emitter.instruction("mov x0, sp");                                          // pass the descriptor address
    emitter.instruction("bl __rt_extract_entry");
    emitter.instruction("cmp x0, #0");                                          // a negative result is the $this guard
    emitter.instruction("b.lt __rt_extract_return_neg1");
    emitter.instruction("add x24, x24, x0");                                    // accumulate the import count
    emitter.instruction("cbnz x27, __rt_extract_packed_advance");               // packed loops advance their index
    emitter.instruction("b __rt_extract_hash_loop");
    emitter.label("__rt_extract_packed_advance");
    emitter.instruction("add x28, x28, #1");                                    // advance the packed element index
    emitter.instruction("b __rt_extract_packed_loop");

    emitter.label("__rt_extract_return_neg1");
    emitter.instruction("mov x0, #-1");                                         // report the $this guard to the caller
    emitter.instruction("b __rt_extract_epilogue");
    emitter.label("__rt_extract_return_count");
    emitter.instruction("mov x0, x24");                                         // return the import count
    emitter.label("__rt_extract_epilogue");
    emitter.instruction("ldp x27, x28, [sp, #192]");
    emitter.instruction("ldp x25, x26, [sp, #176]");
    emitter.instruction("ldp x23, x24, [sp, #160]");
    emitter.instruction("ldp x21, x22, [sp, #144]");
    emitter.instruction("ldp x19, x20, [sp, #128]");
    emitter.instruction("ldp x29, x30, [sp, #208]");
    emitter.instruction("add sp, sp, #224");
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_extract_entry(x0=desc, x1=mask) -> x0=0|1|-1` mode logic.
///
/// The descriptor carries scope, flags, prefix, key (low/high word; high word -1 marks an
/// integer key) and the concrete value triple. `x1` addresses the caller's reload access-mask
/// slot. Returns 1 when the variable was imported, 0 when the mode skipped it, and -1 when a
/// `this` key must raise the Error.
fn emit_extract_entry_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_entry ---");
    emitter.label_global("__rt_extract_entry");
    // -- frame: locals [0..32), saved registers [32..128) --
    emitter.instruction("sub sp, sp, #128");
    emitter.instruction("stp x29, x30, [sp, #112]");                             // save frame linkage
    emitter.instruction("add x29, sp, #112");
    emitter.instruction("stp x19, x20, [sp, #32]");                              // preserve descriptor and scope
    emitter.instruction("stp x21, x22, [sp, #48]");                              // preserve flags and prefix pointer
    emitter.instruction("stp x23, x24, [sp, #64]");                              // preserve prefix length and key low
    emitter.instruction("stp x25, x26, [sp, #80]");                              // preserve key high and mode byte
    emitter.instruction("stp x27, x28, [sp, #96]");                              // preserve name pointer and mask slot
    emitter.instruction("mov x19, x0");                                         // keep the descriptor address
    emitter.instruction("mov x28, x1");                                         // keep the reload access-mask slot address
    emitter.instruction("ldr x20, [x19]");                                      // load the scope handle
    emitter.instruction("ldr x21, [x19, #8]");                                  // load the flags word
    emitter.instruction("ldr x22, [x19, #16]");                                 // load the prefix pointer
    emitter.instruction("ldr x23, [x19, #24]");                                 // load the prefix length
    emitter.instruction("ldr x24, [x19, #32]");                                 // load the key low word
    emitter.instruction("ldr x25, [x19, #40]");                                 // load the key high word
    emitter.instruction("and x26, x21, #0xff");                                 // isolate the extract mode byte

    // -- integer keys import only under PREFIX_ALL / PREFIX_INVALID --
    emitter.instruction("cmp x25, #-1");                                        // does the key carry the integer marker?
    emitter.instruction("b.ne __rt_extract_entry_string_key");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_ALL}"));
    emitter.instruction("b.eq __rt_extract_entry_numeric_name");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_INVALID}"));
    emitter.instruction("b.ne __rt_extract_entry_return0");
    emitter.label("__rt_extract_entry_numeric_name");
    emitter.instruction("mov x0, x24");                                         // format the integer key
    emitter.instruction("bl __rt_itoa");                                        // x1 = digits pointer, x2 = digits length
    emitter.instruction("add x9, x23, x2");                                     // joined length = plen + 1 + digits
    emitter.instruction("add x9, x9, #1");
    emitter.instruction("str x9, [sp]");                                        // keep the joined name length
    emitter.instruction("mov x3, x2");                                          // pass the digits length
    emitter.instruction("mov x2, x1");                                          // pass the digits pointer
    emitter.instruction("mov x1, x23");                                         // pass the prefix length
    emitter.instruction("mov x0, x22");                                         // pass the prefix pointer
    emitter.instruction("bl __rt_extract_prefix_name");                         // build prefix + '_' + digits
    emitter.instruction("mov x27, x0");                                         // keep the joined name pointer
    emitter.instruction("b __rt_extract_entry_check_final");

    // -- string keys dispatch on the extract mode byte --
    emitter.label("__rt_extract_entry_string_key");
    emitter.instruction(&format!("cmp x26, #{EXTR_OVERWRITE}"));
    emitter.instruction("b.eq __rt_extract_entry_overwrite");
    emitter.instruction(&format!("cmp x26, #{EXTR_SKIP}"));
    emitter.instruction("b.eq __rt_extract_entry_skip");
    emitter.instruction(&format!("cmp x26, #{EXTR_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_find_key");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_SAME}"));
    emitter.instruction("b.eq __rt_extract_entry_prefix_same");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_ALL}"));
    emitter.instruction("b.eq __rt_extract_entry_prefix_all");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_INVALID}"));
    emitter.instruction("b.eq __rt_extract_entry_prefix_invalid");
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_find_key");
    emitter.instruction("b __rt_extract_entry_return0");                        // defensive: unknown mode byte

    // -- EXTR_OVERWRITE: valid names import, overwriting existing variables --
    emitter.label("__rt_extract_entry_overwrite");
    emitter.instruction("mov x0, x24");                                         // validate the key as an identifier
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbz x0, __rt_extract_entry_return0");
    emitter.instruction("mov x0, x24");                                         // $this raises the Error
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_return_neg1");
    emitter.instruction("b __rt_extract_entry_find_key");                       // find, then check $GLOBALS

    // -- EXTR_SKIP: valid names import only when the variable does not exist --
    emitter.label("__rt_extract_entry_skip");
    emitter.instruction("mov x0, x24");                                         // validate the key as an identifier
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbz x0, __rt_extract_entry_return0");
    emitter.instruction("mov x0, x24");                                         // $this is skipped silently under SKIP
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_return0");
    emitter.instruction("b __rt_extract_entry_find_key");

    // -- EXTR_PREFIX_SAME: collisions import under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_same");
    emitter.instruction("cbz x25, __rt_extract_entry_return0");                 // empty keys are skipped
    emitter.instruction("b __rt_extract_entry_find_key");

    // -- EXTR_PREFIX_ALL: every non-empty string key imports under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_all");
    emitter.instruction("cbz x25, __rt_extract_entry_return0");                 // empty keys are skipped
    emitter.instruction("b __rt_extract_entry_make_prefix");

    // -- EXTR_PREFIX_INVALID: invalid or $this keys import under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_invalid");
    emitter.instruction("mov x0, x24");                                         // validate the key as an identifier
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbnz x0, __rt_extract_entry_pi_valid");
    emitter.instruction("b __rt_extract_entry_make_prefix");                    // invalid keys take the prefix
    emitter.label("__rt_extract_entry_pi_valid");
    emitter.instruction("mov x0, x24");                                         // $this takes the prefix too
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_make_prefix");
    emitter.instruction("mov x0, x24");                                         // valid ordinary keys import as-is
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_extract_copy_name");
    emitter.instruction("mov x27, x0");                                         // keep the copied name pointer
    emitter.instruction("str x25, [sp]");                                       // keep the copied name length
    emitter.instruction("b __rt_extract_entry_store");

    // -- shared scope lookup for the key; each mode rejoins with its own verdict --
    emitter.label("__rt_extract_entry_find_key");
    emitter.instruction("mov x0, x20");                                         // pass the scope handle
    emitter.instruction("mov x1, x24");                                         // pass the key pointer
    emitter.instruction("mov x2, x25");                                         // pass the key length
    emitter.instruction("add x3, sp, #8");                                      // out cell slot
    emitter.instruction("add x4, sp, #16");                                     // out flags slot
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // look the name up in the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("ldr w9, [sp, #16]");                                   // load the lookup flags
    emitter.instruction(&format!("tst w9, #{FLAG_PRESENT}"));                   // does the name exist in the scope?
    emitter.instruction("b.eq __rt_extract_entry_find_missing");
    emitter.instruction("ldr x9, [sp, #8]");                                    // load the existing cell
    emitter.instruction("cbnz x9, __rt_extract_entry_find_defined");
    emitter.instruction("b __rt_extract_entry_find_undef");

    // -- mode verdicts after the lookup --
    emitter.label("__rt_extract_entry_find_missing");
    emitter.instruction(&format!("cmp x26, #{EXTR_OVERWRITE}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // OVERWRITE adds new names
    emitter.instruction(&format!("cmp x26, #{EXTR_SKIP}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // SKIP adds new names
    emitter.instruction(&format!("cmp x26, #{EXTR_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_return0");                     // IF_EXISTS skips missing names
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_SAME}"));
    emitter.instruction("b.eq __rt_extract_entry_ps_missing");                  // PREFIX_SAME validates missing names
    emitter.instruction("b __rt_extract_entry_return0");                        // PREFIX_IF_EXISTS skips missing names
    emitter.label("__rt_extract_entry_find_defined");
    emitter.instruction(&format!("cmp x26, #{EXTR_OVERWRITE}"));
    emitter.instruction("b.eq __rt_extract_entry_overwrite_defined");           // OVERWRITE checks $GLOBALS
    emitter.instruction(&format!("cmp x26, #{EXTR_SKIP}"));
    emitter.instruction("b.eq __rt_extract_entry_return0");                     // SKIP skips defined names
    emitter.instruction(&format!("cmp x26, #{EXTR_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_if_exists_defined");           // IF_EXISTS validates defined names
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_SAME}"));
    emitter.instruction("b.eq __rt_extract_entry_make_prefix");                 // PREFIX_SAME prefixes collisions
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_make_prefix");                 // PREFIX_IF_EXISTS prefixes defined names
    emitter.instruction("b __rt_extract_entry_return0");                        // defensive
    emitter.label("__rt_extract_entry_find_undef");
    emitter.instruction(&format!("cmp x26, #{EXTR_OVERWRITE}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // OVERWRITE fills undefined names
    emitter.instruction(&format!("cmp x26, #{EXTR_SKIP}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // SKIP fills undefined names
    emitter.instruction(&format!("cmp x26, #{EXTR_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_return0");                     // IF_EXISTS skips undefined names
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_SAME}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // PREFIX_SAME fills undefined names directly
    emitter.instruction(&format!("cmp x26, #{EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("b.eq __rt_extract_entry_store_key");                   // PREFIX_IF_EXISTS fills undefined names directly
    emitter.instruction("b __rt_extract_entry_return0");                        // defensive

    // -- OVERWRITE with an existing variable: $GLOBALS is skipped --
    emitter.label("__rt_extract_entry_overwrite_defined");
    emitter.instruction("mov x0, x24");                                         // compare the key with $GLOBALS
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_globals_name");
    emitter.instruction("mov x3, #7");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_return0");
    emitter.instruction("b __rt_extract_entry_store_key");

    // -- IF_EXISTS with an existing defined variable: validate, then $GLOBALS/$this guards --
    emitter.label("__rt_extract_entry_if_exists_defined");
    emitter.instruction("mov x0, x24");                                         // validate the key as an identifier
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbz x0, __rt_extract_entry_return0");
    emitter.instruction("mov x0, x24");                                         // $GLOBALS is skipped
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_globals_name");
    emitter.instruction("mov x3, #7");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_return0");
    emitter.instruction("mov x0, x24");                                         // $this raises the Error
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_return_neg1");
    emitter.instruction("b __rt_extract_entry_store_key");

    // -- PREFIX_SAME with a missing variable: validate, $this takes the prefix --
    emitter.label("__rt_extract_entry_ps_missing");
    emitter.instruction("mov x0, x24");                                         // validate the key as an identifier
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbz x0, __rt_extract_entry_return0");
    emitter.instruction("mov x0, x24");                                         // $this takes the prefix path
    emitter.instruction("mov x1, x25");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_make_prefix");
    emitter.instruction("b __rt_extract_entry_store_key");

    // -- import under the key itself (heap-copied name) --
    emitter.label("__rt_extract_entry_store_key");
    emitter.instruction("mov x0, x24");                                         // copy the key bytes
    emitter.instruction("mov x1, x25");
    emitter.instruction("bl __rt_extract_copy_name");
    emitter.instruction("mov x27, x0");                                         // keep the copied name pointer
    emitter.instruction("str x25, [sp]");                                       // keep the copied name length
    emitter.instruction("b __rt_extract_entry_store");

    // -- import under prefix + '_' + key (heap-copied joined name) --
    emitter.label("__rt_extract_entry_make_prefix");
    emitter.instruction("add x9, x23, x25");                                    // joined length = plen + 1 + key len
    emitter.instruction("add x9, x9, #1");
    emitter.instruction("str x9, [sp]");                                        // keep the joined name length
    emitter.instruction("mov x0, x22");                                         // pass the prefix pointer
    emitter.instruction("mov x1, x23");                                         // pass the prefix length
    emitter.instruction("mov x2, x24");                                         // pass the key pointer
    emitter.instruction("mov x3, x25");                                         // pass the key length
    emitter.instruction("bl __rt_extract_prefix_name");
    emitter.instruction("mov x27, x0");                                         // keep the joined name pointer

    // -- joined names must be valid identifiers and must not be $this --
    emitter.label("__rt_extract_entry_check_final");
    emitter.instruction("mov x0, x27");                                         // validate the joined name
    emitter.instruction("ldr x1, [sp]");
    emitter.instruction("bl __rt_valid_var_name");
    emitter.instruction("cbz x0, __rt_extract_entry_free_return0");
    emitter.instruction("mov x0, x27");                                         // a joined $this raises the Error
    emitter.instruction("ldr x1, [sp]");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_extract_entry_free_return_neg1");

    // -- store: box the concrete value, then insert or update the scope entry --
    emitter.label("__rt_extract_entry_store");
    emitter.instruction("ldr x0, [x19, #48]");                                  // pass the concrete value tag
    emitter.instruction("ldr x1, [x19, #56]");                                  // pass the concrete low word
    emitter.instruction("ldr x2, [x19, #64]");                                  // pass the concrete high word
    emitter.instruction("bl __rt_mixed_from_value");                            // box the value (retains the payload)
    emitter.instruction("str x0, [sp, #24]");                                   // keep the fresh cell
    emitter.instruction("mov x0, x20");                                         // look the name up to pick insert vs update
    emitter.instruction("mov x1, x27");
    emitter.instruction("ldr x2, [sp]");
    emitter.instruction("add x3, sp, #8");
    emitter.instruction("add x4, sp, #16");
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // look the name up in the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("ldr w9, [sp, #16]");                                   // load the lookup flags
    emitter.instruction(&format!("tst w9, #{FLAG_PRESENT}"));
    emitter.instruction("b.eq __rt_extract_entry_store_insert");
    emitter.instruction("mov x0, x20");                                         // update: the setter keeps the old name
    emitter.instruction("mov x1, x27");
    emitter.instruction("ldr x2, [sp]");
    emitter.instruction("ldr x3, [sp, #24]");                                   // pass the fresh cell
    emitter.instruction(&format!("mov x4, #{FLAG_OWNED}"));                     // the scope owns the cell
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_set")); // write the imported cell into the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("b __rt_extract_entry_return1");                        // the mask marking and name release happen there
    emitter.label("__rt_extract_entry_store_insert");
    emitter.instruction("mov x0, x20");                                         // insert: the scope takes the name copy
    emitter.instruction("mov x1, x27");
    emitter.instruction("ldr x2, [sp]");
    emitter.instruction("ldr x3, [sp, #24]");                                   // pass the fresh cell
    emitter.instruction(&format!("mov x4, #{}", FLAG_OWNED | FLAG_NAME_OWNED)); // the scope owns cell and name
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_set")); // write the imported cell into the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("b __rt_extract_entry_return1");

    // -- return paths --
    emitter.label("__rt_extract_entry_free_return0");
    emitter.instruction("mov x0, x27");                                         // release the rejected name copy
    emitter.instruction("bl __rt_heap_free");
    emitter.instruction("b __rt_extract_entry_return0");
    emitter.label("__rt_extract_entry_free_return_neg1");
    emitter.instruction("mov x0, x27");                                         // release the rejected name copy
    emitter.instruction("bl __rt_heap_free");
    emitter.instruction("b __rt_extract_entry_return_neg1");
    emitter.label("__rt_extract_entry_return1");
    // -- mark the imported name in the caller's reload access mask (FNV-1a bit, mirroring eval_scope_name_mask) --
    emitter.instruction("ldr x10, [x28]");                                      // load the current mask bits
    emitter.instruction("mov x11, x27");                                        // cursor over the imported name bytes
    emitter.instruction("ldr x12, [sp]");                                       // remaining name length
    abi::emit_load_int_immediate(emitter, "x13", EVAL_MASK_FNV_OFFSET as i64);  // seed the FNV-1a hash
    abi::emit_load_int_immediate(emitter, "x14", EVAL_MASK_FNV_PRIME as i64);   // keep the FNV-1a prime
    emitter.label("__rt_extract_entry_mask_loop");
    emitter.instruction("cbz x12, __rt_extract_entry_mask_done");               // stop after the final name byte
    emitter.instruction("ldrb w15, [x11], #1");                                 // load one name byte and advance
    emitter.instruction("eor x13, x13, x15");                                   // hash ^= byte
    emitter.instruction("mul x13, x13, x14");                                   // hash *= prime
    emitter.instruction("sub x12, x12, #1");                                    // consume one byte
    emitter.instruction("b __rt_extract_entry_mask_loop");
    emitter.label("__rt_extract_entry_mask_done");
    emitter.instruction("and x13, x13, #63");                                   // isolate the mask bit index
    emitter.instruction("mov x14, #1");                                         // build the bit value
    emitter.instruction("lsl x13, x14, x13");                                   // shift 1 by the bit index
    emitter.instruction("orr x10, x10, x13");                                   // mark the name as accessed
    emitter.instruction("str x10, [x28]");                                      // publish the updated mask
    // -- the update path kept the old scope name: release our copy --
    emitter.instruction("ldr w9, [sp, #16]");                                   // reload the store-time lookup flags
    emitter.instruction(&format!("tst w9, #{FLAG_PRESENT}"));                   // an update kept the old name
    emitter.instruction("b.eq __rt_extract_entry_return1_nofree");              // an insert transferred the name to the scope
    emitter.instruction("mov x0, x27");                                         // release the unused name copy
    emitter.instruction("bl __rt_heap_free");
    emitter.label("__rt_extract_entry_return1_nofree");
    emitter.instruction("mov x0, #1");                                          // report one imported variable
    emitter.instruction("b __rt_extract_entry_epilogue");
    emitter.label("__rt_extract_entry_return0");
    emitter.instruction("mov x0, #0");                                          // report a skipped element
    emitter.instruction("b __rt_extract_entry_epilogue");
    emitter.label("__rt_extract_entry_return_neg1");
    emitter.instruction("mov x0, #-1");                                         // report the $this guard
    emitter.label("__rt_extract_entry_epilogue");
    emitter.instruction("ldp x27, x28, [sp, #96]");
    emitter.instruction("ldp x25, x26, [sp, #80]");
    emitter.instruction("ldp x23, x24, [sp, #64]");
    emitter.instruction("ldp x21, x22, [sp, #48]");
    emitter.instruction("ldp x19, x20, [sp, #32]");
    emitter.instruction("ldp x29, x30, [sp, #112]");
    emitter.instruction("add sp, sp, #128");
    emitter.instruction("ret");
}
