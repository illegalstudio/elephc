//! Purpose:
//! Emits the x86_64 (System V AMD64) `__rt_extract` container walker and the
//! `__rt_extract_entry` per-element mode logic backing the PHP builtin `extract()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::arrays::extract::emit_extract` for x86_64 targets.
//! - The `extract()` lowering in `codegen::lower_inst::builtins::scope_builtins`.
//!
//! Key details:
//! - Semantics are identical to the AArch64 walkers in `extract_run.rs`; only the register
//!   convention differs (arguments rdi/rsi/rdx/rcx/r8, result rax, callee-saved rbx/r12-r15).
//! - The mode matrix mirrors php-src ext/standard/array.c `php_extract_*` exactly: numeric keys
//!   import only under EXTR_PREFIX_ALL / EXTR_PREFIX_INVALID, packed (indexed) containers import
//!   nothing under every other mode, `this` reports php-src's "Cannot re-assign $this" Error as
//!   a -1 count (EXTR_SKIP skips it silently), and `GLOBALS` is skipped under EXTR_OVERWRITE /
//!   EXTR_IF_EXISTS when the name already exists in the scope.
//! - EXTR_REFS is accepted and validated but imports by value (tracked as a follow-up bead);
//!   imported names are heap copies flagged EVAL_SCOPE_FLAG_NAME_OWNED so the scope destructor
//!   releases them, and the helper frees its copy whenever the scope update path kept the old
//!   name.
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

/// Emits the x86_64 extract() walkers.
pub(super) fn emit_extract_run_x86_64(emitter: &mut Emitter) {
    emit_extract_x86_64(emitter);
    emit_extract_entry_x86_64(emitter);
}

/// Emits the x86_64 `__rt_extract(rdi=scope, rsi=array, rdx=flags, rcx=pptr, r8=plen, r9=mask) -> rax`.
///
/// `r9` addresses the caller's reload access-mask slot; every imported name ORs its FNV bit
/// into that slot so the caller's masked scope reload writes back only imported names.
fn emit_extract_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract ---");
    emitter.label_global("__rt_extract");
    // -- frame: saved registers [rbp-8..rbp-40), slots [rbp-48..rbp-112), descriptor [rbp-184..rbp-120) --
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the scope handle
    emitter.instruction("push r12");                                            // preserve the container pointer
    emitter.instruction("push r13");                                            // preserve the flags word
    emitter.instruction("push r14");                                            // preserve the prefix pointer
    emitter.instruction("push r15");                                            // preserve the prefix length
    emitter.instruction("sub rsp, 152");                                        // reserve slots and the descriptor, keeping calls aligned
    emitter.instruction("mov rbx, rdi");                                        // keep the scope handle
    emitter.instruction("mov r12, rsi");                                        // keep the array argument
    emitter.instruction("mov r13, rdx");                                        // keep the full flags word
    emitter.instruction("mov r14, rcx");                                        // keep the prefix pointer
    emitter.instruction("mov r15, r8");                                         // keep the prefix length
    emitter.instruction("mov rax, rdx");                                        // isolate the extract mode byte
    emitter.instruction("and rax, 0xff");
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // keep the mode byte
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // import count starts at zero
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // keep the caller's reload access-mask slot address

    // -- unwrap the array argument into a container pointer plus a packed flag --
    emitter.instruction("mov rax, r12");                                        // probe the array argument's heap kind
    emitter.instruction("call __rt_heap_kind");
    emitter.instruction(&format!("cmp rax, {KIND_MIXED}"));                     // a boxed Mixed cell wraps the container
    emitter.instruction("je __rt_extract_unwrap_mixed");
    emitter.instruction(&format!("cmp rax, {KIND_PACKED}"));                    // a raw packed container is used directly
    emitter.instruction("je __rt_extract_container_packed");
    emitter.instruction(&format!("cmp rax, {KIND_HASH}"));                      // a raw hash container is used directly
    emitter.instruction("je __rt_extract_container_hash");
    emitter.instruction("jmp __rt_extract_return_count");                       // anything else imports nothing
    emitter.label("__rt_extract_unwrap_mixed");
    emitter.instruction("mov rax, r12");                                        // unwrap the boxed container
    emitter.instruction("call __rt_mixed_unbox");
    emitter.instruction(&format!("cmp rax, {TAG_PACKED_ARRAY}"));               // tag 4 wraps a packed container
    emitter.instruction("je __rt_extract_unwrapped_packed");
    emitter.instruction(&format!("cmp rax, {TAG_HASH}"));                       // tag 5 wraps a hash container
    emitter.instruction("je __rt_extract_unwrapped_hash");
    emitter.instruction("jmp __rt_extract_return_count");                       // a mixed non-array imports nothing
    emitter.label("__rt_extract_unwrapped_packed");
    emitter.instruction("mov r12, rdi");                                        // the container is the low payload word
    emitter.instruction("jmp __rt_extract_container_packed");
    emitter.label("__rt_extract_unwrapped_hash");
    emitter.instruction("mov r12, rdi");                                        // the container is the low payload word
    emitter.instruction("jmp __rt_extract_container_hash");
    emitter.label("__rt_extract_container_packed");
    emitter.instruction("mov QWORD PTR [rbp - 80], 1");                         // mark the container as packed
    emitter.instruction("jmp __rt_extract_have_container");
    emitter.label("__rt_extract_container_hash");
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // mark the container as a hash
    emitter.label("__rt_extract_have_container");

    // -- packed containers import only under PREFIX_ALL / PREFIX_INVALID (php-src HT_IS_PACKED) --
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // hash containers skip the packed guard
    emitter.instruction("je __rt_extract_hash_setup");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_ALL}"));
    emitter.instruction("je __rt_extract_packed_setup");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_INVALID}"));
    emitter.instruction("jne __rt_extract_return_count");                       // every other mode imports nothing from packed arrays
    emitter.label("__rt_extract_packed_setup");
    emitter.instruction("mov rax, QWORD PTR [r12]");                            // load the element count
    emitter.instruction("mov QWORD PTR [rbp - 96], rax");                       // keep the loop bound
    emitter.instruction("mov rax, QWORD PTR [r12 + 16]");                       // load the element stride
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // keep the stride
    emitter.instruction("mov rax, QWORD PTR [r12 - 8]");                        // load the packed kind word
    emitter.instruction("shr rax, 8");                                          // shift the value_type lane down
    emitter.instruction("and rax, 0x7f");                                       // isolate the element value_type tag
    emitter.instruction("mov QWORD PTR [rbp - 112], rax");                      // keep the value_type tag
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // element index starts at zero
    emitter.label("__rt_extract_packed_loop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // reload the element index
    emitter.instruction("cmp rax, QWORD PTR [rbp - 96]");                       // stop after the final element
    emitter.instruction("jae __rt_extract_return_count");
    emitter.instruction("mov r10, QWORD PTR [rbp - 104]");                      // reload the element stride
    emitter.instruction("mov r11, QWORD PTR [rbp - 88]");                       // reload the element index
    emitter.instruction("imul r11, r10");                                       // index * stride
    emitter.instruction("lea r11, [r12 + r11 + 24]");                           // element address past the header
    emitter.instruction("mov rax, QWORD PTR [rbp - 112]");                      // reload the value_type tag
    emitter.instruction(&format!("cmp rax, {TAG_NESTED_MIXED}"));               // value_type 7 slots hold boxed cells
    emitter.instruction("je __rt_extract_packed_cell");
    emitter.instruction(&format!("cmp rax, {TAG_STRING}"));                     // value_type 1 slots hold (ptr, len) pairs
    emitter.instruction("je __rt_extract_packed_string");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // raw slots load one payload word
    emitter.instruction("xor edx, edx");                                        // raw slots carry no high word
    emitter.instruction("jmp __rt_extract_packed_deref");                       // the value_type tag stays in rax
    emitter.label("__rt_extract_packed_string");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the string pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the string length
    emitter.instruction(&format!("mov rax, {TAG_STRING}"));                     // the runtime tag is string
    emitter.instruction("jmp __rt_extract_packed_deref");
    emitter.label("__rt_extract_packed_cell");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the boxed cell pointer
    emitter.instruction(&format!("mov rax, {TAG_NESTED_MIXED}"));               // present the slot as a boxed payload
    emitter.instruction("xor edx, edx");
    emitter.label("__rt_extract_packed_deref");
    emitter.instruction("call __rt_extract_deref");                             // reduce to a concrete (tag, lo, hi)
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // descriptor value tag
    emitter.instruction("mov QWORD PTR [rbp - 128], rdi");                      // descriptor value low word
    emitter.instruction("mov QWORD PTR [rbp - 120], rdx");                      // descriptor value high word
    emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                       // descriptor key low word = element index
    emitter.instruction("mov QWORD PTR [rbp - 152], rax");
    emitter.instruction("mov QWORD PTR [rbp - 144], -1");                       // integer keys carry the -1 high word
    emitter.instruction("jmp __rt_extract_call_entry");

    // -- hash containers walk the insertion-order chain --
    emitter.label("__rt_extract_hash_setup");
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // cursor 0 starts a fresh walk
    emitter.label("__rt_extract_hash_loop");
    emitter.instruction("mov rdi, r12");                                        // pass the hash container
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // pass the resume cursor
    emitter.instruction("call __rt_hash_iter_next");
    emitter.instruction("cmp rax, -1");                                         // the done sentinel ends the walk
    emitter.instruction("je __rt_extract_return_count");
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the next cursor
    emitter.instruction("mov QWORD PTR [rbp - 152], rdi");                      // descriptor key low word
    emitter.instruction("mov QWORD PTR [rbp - 144], rdx");                      // descriptor key high word
    emitter.instruction("mov rax, r9");                                         // present the entry value tag
    emitter.instruction("mov rdi, rcx");                                        // present the entry value low word
    emitter.instruction("mov rdx, r8");                                         // present the entry value high word
    emitter.instruction("call __rt_extract_deref");                             // reduce to a concrete (tag, lo, hi)
    emitter.instruction("mov QWORD PTR [rbp - 136], rax");                      // descriptor value tag
    emitter.instruction("mov QWORD PTR [rbp - 128], rdi");                      // descriptor value low word
    emitter.instruction("mov QWORD PTR [rbp - 120], rdx");                      // descriptor value high word
    emitter.label("__rt_extract_call_entry");
    emitter.instruction("mov QWORD PTR [rbp - 184], rbx");                      // descriptor scope handle
    emitter.instruction("mov QWORD PTR [rbp - 176], r13");                      // descriptor flags word
    emitter.instruction("mov QWORD PTR [rbp - 168], r14");                      // descriptor prefix pointer
    emitter.instruction("mov QWORD PTR [rbp - 160], r15");                      // descriptor prefix length
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // pass the reload access-mask slot address
    emitter.instruction("lea rdi, [rbp - 184]");                                // pass the descriptor address
    emitter.instruction("call __rt_extract_entry");
    emitter.instruction("test rax, rax");                                       // a negative result is the $this guard
    emitter.instruction("js __rt_extract_return_neg1");
    emitter.instruction("add QWORD PTR [rbp - 56], rax");                       // accumulate the import count
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // packed loops advance their index
    emitter.instruction("jne __rt_extract_packed_advance");
    emitter.instruction("jmp __rt_extract_hash_loop");
    emitter.label("__rt_extract_packed_advance");
    emitter.instruction("add QWORD PTR [rbp - 88], 1");                         // advance the packed element index
    emitter.instruction("jmp __rt_extract_packed_loop");

    emitter.label("__rt_extract_return_neg1");
    emitter.instruction("mov rax, -1");                                         // report the $this guard to the caller
    emitter.instruction("jmp __rt_extract_epilogue");
    emitter.label("__rt_extract_return_count");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // return the import count
    emitter.label("__rt_extract_epilogue");
    emitter.instruction("add rsp, 152");                                        // release slots and the descriptor
    emitter.instruction("pop r15");                                             // restore the prefix length register
    emitter.instruction("pop r14");                                             // restore the prefix pointer register
    emitter.instruction("pop r13");                                             // restore the flags register
    emitter.instruction("pop r12");                                             // restore the container register
    emitter.instruction("pop rbx");                                             // restore the scope register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_extract_entry(rdi=desc, rsi=mask) -> rax=0|1|-1` mode logic.
///
/// `rsi` addresses the caller's reload access-mask slot.
fn emit_extract_entry_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_entry ---");
    emitter.label_global("__rt_extract_entry");
    // -- frame: saved registers [rbp-8..rbp-40), slots [rbp-48..rbp-128) --
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the descriptor address
    emitter.instruction("push r12");                                            // preserve the scope handle
    emitter.instruction("push r13");                                            // preserve the flags word
    emitter.instruction("push r14");                                            // preserve the prefix pointer
    emitter.instruction("push r15");                                            // preserve the prefix length
    emitter.instruction("sub rsp, 88");                                         // reserve lookup slots, keeping calls aligned
    emitter.instruction("mov rbx, rdi");                                        // keep the descriptor address
    emitter.instruction("mov QWORD PTR [rbp - 120], rsi");                      // keep the reload access-mask slot address
    emitter.instruction("mov r12, QWORD PTR [rbx]");                            // load the scope handle
    emitter.instruction("mov r13, QWORD PTR [rbx + 8]");                        // load the flags word
    emitter.instruction("mov r14, QWORD PTR [rbx + 16]");                       // load the prefix pointer
    emitter.instruction("mov r15, QWORD PTR [rbx + 24]");                       // load the prefix length
    emitter.instruction("mov rax, QWORD PTR [rbx + 32]");                       // load the key low word
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the key low word
    emitter.instruction("mov rax, QWORD PTR [rbx + 40]");                       // load the key high word
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the key high word
    emitter.instruction("mov rax, r13");                                        // isolate the extract mode byte
    emitter.instruction("and rax, 0xff");
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // keep the mode byte

    // -- integer keys import only under PREFIX_ALL / PREFIX_INVALID --
    emitter.instruction("cmp QWORD PTR [rbp - 64], -1");                        // does the key carry the integer marker?
    emitter.instruction("jne __rt_extract_entry_string_key");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_ALL}"));
    emitter.instruction("je __rt_extract_entry_numeric_name");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_INVALID}"));
    emitter.instruction("jne __rt_extract_entry_return0");
    emitter.label("__rt_extract_entry_numeric_name");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // format the integer key
    emitter.instruction("call __rt_itoa");                                      // rax = digits pointer, rdx = digits length
    emitter.instruction("lea r8, [r15 + rdx + 1]");                             // joined length = plen + 1 + digits
    emitter.instruction("mov QWORD PTR [rbp - 88], r8");                        // keep the joined name length
    emitter.instruction("mov rcx, rdx");                                        // pass the digits length
    emitter.instruction("mov rdx, rax");                                        // pass the digits pointer
    emitter.instruction("mov rsi, r15");                                        // pass the prefix length
    emitter.instruction("mov rdi, r14");                                        // pass the prefix pointer
    emitter.instruction("call __rt_extract_prefix_name");                       // build prefix + '_' + digits
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the joined name pointer
    emitter.instruction("jmp __rt_extract_entry_check_final");

    // -- string keys dispatch on the extract mode byte --
    emitter.label("__rt_extract_entry_string_key");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_OVERWRITE}"));
    emitter.instruction("je __rt_extract_entry_overwrite");
    emitter.instruction(&format!("cmp rax, {EXTR_SKIP}"));
    emitter.instruction("je __rt_extract_entry_skip");
    emitter.instruction(&format!("cmp rax, {EXTR_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_find_key");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_SAME}"));
    emitter.instruction("je __rt_extract_entry_prefix_same");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_ALL}"));
    emitter.instruction("je __rt_extract_entry_prefix_all");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_INVALID}"));
    emitter.instruction("je __rt_extract_entry_prefix_invalid");
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_find_key");
    emitter.instruction("jmp __rt_extract_entry_return0");                      // defensive: unknown mode byte

    // -- EXTR_OVERWRITE: valid names import, overwriting existing variables --
    emitter.label("__rt_extract_entry_overwrite");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // validate the key as an identifier
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_extract_entry_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $this raises the Error
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_return_neg1");
    emitter.instruction("jmp __rt_extract_entry_find_key");                     // find, then check $GLOBALS

    // -- EXTR_SKIP: valid names import only when the variable does not exist --
    emitter.label("__rt_extract_entry_skip");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // validate the key as an identifier
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_extract_entry_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $this is skipped silently under SKIP
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_return0");
    emitter.instruction("jmp __rt_extract_entry_find_key");

    // -- EXTR_PREFIX_SAME: collisions import under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_same");
    emitter.instruction("cmp QWORD PTR [rbp - 64], 0");                         // empty keys are skipped
    emitter.instruction("je __rt_extract_entry_return0");
    emitter.instruction("jmp __rt_extract_entry_find_key");

    // -- EXTR_PREFIX_ALL: every non-empty string key imports under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_all");
    emitter.instruction("cmp QWORD PTR [rbp - 64], 0");                         // empty keys are skipped
    emitter.instruction("je __rt_extract_entry_return0");
    emitter.instruction("jmp __rt_extract_entry_make_prefix");

    // -- EXTR_PREFIX_INVALID: invalid or $this keys import under the prefixed name --
    emitter.label("__rt_extract_entry_prefix_invalid");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // validate the key as an identifier
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_pi_valid");
    emitter.instruction("jmp __rt_extract_entry_make_prefix");                  // invalid keys take the prefix
    emitter.label("__rt_extract_entry_pi_valid");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $this takes the prefix too
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_make_prefix");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // valid ordinary keys import as-is
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_extract_copy_name");
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the copied name pointer
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // keep the copied name length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");
    emitter.instruction("jmp __rt_extract_entry_store");

    // -- shared scope lookup for the key; each mode rejoins with its own verdict --
    emitter.label("__rt_extract_entry_find_key");
    emitter.instruction("mov rdi, r12");                                        // pass the scope handle
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // pass the key pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 64]");                       // pass the key length
    emitter.instruction("lea rcx, [rbp - 96]");                                 // out cell slot
    emitter.instruction("lea r8, [rbp - 104]");                                 // out flags slot
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // look the name up in the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("mov eax, DWORD PTR [rbp - 104]");                      // load the lookup flags
    emitter.instruction(&format!("test eax, {FLAG_PRESENT}"));                  // does the name exist in the scope?
    emitter.instruction("jz __rt_extract_entry_find_missing");
    emitter.instruction("cmp QWORD PTR [rbp - 96], 0");                         // load the existing cell
    emitter.instruction("jne __rt_extract_entry_find_defined");
    emitter.instruction("jmp __rt_extract_entry_find_undef");

    // -- mode verdicts after the lookup --
    emitter.label("__rt_extract_entry_find_missing");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_OVERWRITE}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // OVERWRITE adds new names
    emitter.instruction(&format!("cmp rax, {EXTR_SKIP}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // SKIP adds new names
    emitter.instruction(&format!("cmp rax, {EXTR_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_return0");                       // IF_EXISTS skips missing names
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_SAME}"));
    emitter.instruction("je __rt_extract_entry_ps_missing");                    // PREFIX_SAME validates missing names
    emitter.instruction("jmp __rt_extract_entry_return0");                      // PREFIX_IF_EXISTS skips missing names
    emitter.label("__rt_extract_entry_find_defined");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_OVERWRITE}"));
    emitter.instruction("je __rt_extract_entry_overwrite_defined");             // OVERWRITE checks $GLOBALS
    emitter.instruction(&format!("cmp rax, {EXTR_SKIP}"));
    emitter.instruction("je __rt_extract_entry_return0");                       // SKIP skips defined names
    emitter.instruction(&format!("cmp rax, {EXTR_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_if_exists_defined");             // IF_EXISTS validates defined names
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_SAME}"));
    emitter.instruction("je __rt_extract_entry_make_prefix");                   // PREFIX_SAME prefixes collisions
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_make_prefix");                   // PREFIX_IF_EXISTS prefixes defined names
    emitter.instruction("jmp __rt_extract_entry_return0");                      // defensive
    emitter.label("__rt_extract_entry_find_undef");
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // reload the mode byte
    emitter.instruction(&format!("cmp rax, {EXTR_OVERWRITE}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // OVERWRITE fills undefined names
    emitter.instruction(&format!("cmp rax, {EXTR_SKIP}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // SKIP fills undefined names
    emitter.instruction(&format!("cmp rax, {EXTR_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_return0");                       // IF_EXISTS skips undefined names
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_SAME}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // PREFIX_SAME fills undefined names directly
    emitter.instruction(&format!("cmp rax, {EXTR_PREFIX_IF_EXISTS}"));
    emitter.instruction("je __rt_extract_entry_store_key");                     // PREFIX_IF_EXISTS fills undefined names directly
    emitter.instruction("jmp __rt_extract_entry_return0");                      // defensive

    // -- OVERWRITE with an existing variable: $GLOBALS is skipped --
    emitter.label("__rt_extract_entry_overwrite_defined");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // compare the key with $GLOBALS
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_globals_name");
    emitter.instruction("mov rcx, 7");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_return0");
    emitter.instruction("jmp __rt_extract_entry_store_key");

    // -- IF_EXISTS with an existing defined variable: validate, then $GLOBALS/$this guards --
    emitter.label("__rt_extract_entry_if_exists_defined");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // validate the key as an identifier
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_extract_entry_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $GLOBALS is skipped
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_globals_name");
    emitter.instruction("mov rcx, 7");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $this raises the Error
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_return_neg1");
    emitter.instruction("jmp __rt_extract_entry_store_key");

    // -- PREFIX_SAME with a missing variable: validate, $this takes the prefix --
    emitter.label("__rt_extract_entry_ps_missing");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // validate the key as an identifier
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_extract_entry_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // $this takes the prefix path
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_make_prefix");
    emitter.instruction("jmp __rt_extract_entry_store_key");

    // -- import under the key itself (heap-copied name) --
    emitter.label("__rt_extract_entry_store_key");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // copy the key bytes
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");
    emitter.instruction("call __rt_extract_copy_name");
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the copied name pointer
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // keep the copied name length
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");
    emitter.instruction("jmp __rt_extract_entry_store");

    // -- import under prefix + '_' + key (heap-copied joined name) --
    emitter.label("__rt_extract_entry_make_prefix");
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // joined length = plen + 1 + key len
    emitter.instruction("lea rax, [r15 + rax + 1]");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // keep the joined name length
    emitter.instruction("mov rdi, r14");                                        // pass the prefix pointer
    emitter.instruction("mov rsi, r15");                                        // pass the prefix length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // pass the key pointer
    emitter.instruction("mov rcx, QWORD PTR [rbp - 64]");                       // pass the key length
    emitter.instruction("call __rt_extract_prefix_name");
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the joined name pointer

    // -- joined names must be valid identifiers and must not be $this --
    emitter.label("__rt_extract_entry_check_final");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // validate the joined name
    emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");
    emitter.instruction("call __rt_valid_var_name");
    emitter.instruction("test rax, rax");
    emitter.instruction("jz __rt_extract_entry_free_return0");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");                       // a joined $this raises the Error
    emitter.instruction("mov rsi, QWORD PTR [rbp - 88]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_extract_entry_free_return_neg1");

    // -- store: box the concrete value, then insert or update the scope entry --
    emitter.label("__rt_extract_entry_store");
    emitter.instruction("mov rax, QWORD PTR [rbx + 48]");                       // pass the concrete value tag
    emitter.instruction("mov rdi, QWORD PTR [rbx + 56]");                       // pass the concrete low word
    emitter.instruction("mov rsi, QWORD PTR [rbx + 64]");                       // pass the concrete high word (rsi per __rt_mixed_from_value)
    emitter.instruction("call __rt_mixed_from_value");                          // box the value (retains the payload)
    emitter.instruction("mov QWORD PTR [rbp - 112], rax");                      // keep the fresh cell
    emitter.instruction("mov rdi, r12");                                        // look the name up to pick insert vs update
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 88]");
    emitter.instruction("lea rcx, [rbp - 96]");
    emitter.instruction("lea r8, [rbp - 104]");
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // look the name up in the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("mov eax, DWORD PTR [rbp - 104]");                      // load the lookup flags
    emitter.instruction(&format!("test eax, {FLAG_PRESENT}"));
    emitter.instruction("jz __rt_extract_entry_store_insert");
    emitter.instruction("mov rdi, r12");                                        // update: the setter keeps the old name
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 88]");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 112]");                      // pass the fresh cell
    emitter.instruction(&format!("mov r8, {FLAG_OWNED}"));                      // the scope owns the cell
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_set")); // write the imported cell into the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("jmp __rt_extract_entry_return1");                      // the mask marking and name release happen there
    emitter.label("__rt_extract_entry_store_insert");
    emitter.instruction("mov rdi, r12");                                        // insert: the scope takes the name copy
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 88]");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 112]");                      // pass the fresh cell
    emitter.instruction(&format!("mov r8, {}", FLAG_OWNED | FLAG_NAME_OWNED));  // the scope owns cell and name
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_set")); // write the imported cell into the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("jmp __rt_extract_entry_return1");

    // -- return paths --
    emitter.label("__rt_extract_entry_free_return0");
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // release the rejected name copy
    emitter.instruction("call __rt_heap_free");
    emitter.instruction("jmp __rt_extract_entry_return0");
    emitter.label("__rt_extract_entry_free_return_neg1");
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // release the rejected name copy
    emitter.instruction("call __rt_heap_free");
    emitter.instruction("jmp __rt_extract_entry_return_neg1");
    emitter.label("__rt_extract_entry_return1");
    // -- mark the imported name in the caller's reload access mask (FNV-1a bit, mirroring eval_scope_name_mask) --
    emitter.instruction("mov r10, QWORD PTR [rbp - 120]");                      // load the mask slot address
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the current mask bits
    emitter.instruction("mov rsi, QWORD PTR [rbp - 80]");                       // cursor over the imported name bytes
    emitter.instruction("mov rcx, QWORD PTR [rbp - 88]");                       // remaining name length
    emitter.instruction(&format!("mov eax, {:#x}", EVAL_MASK_FNV_OFFSET as u32)); // seed the FNV-1a hash low word (zero-extends)
    emitter.instruction(&format!("mov edi, {:#x}", (EVAL_MASK_FNV_OFFSET >> 32) as u32)); // seed the hash high word
    emitter.instruction("shl rdi, 32");
    emitter.instruction("or rax, rdi");                                         // rax = FNV-1a offset basis
    emitter.instruction(&format!("mov r8d, {:#x}", EVAL_MASK_FNV_PRIME as u32)); // keep the FNV-1a prime low word
    emitter.instruction(&format!("mov edi, {:#x}", (EVAL_MASK_FNV_PRIME >> 32) as u32)); // keep the prime high word
    emitter.instruction("shl rdi, 32");
    emitter.instruction("or r8, rdi");                                          // r8 = FNV-1a prime
    emitter.label("__rt_extract_entry_mask_loop");
    emitter.instruction("test rcx, rcx");                                       // stop after the final name byte
    emitter.instruction("jz __rt_extract_entry_mask_done");
    emitter.instruction("movzx edi, BYTE PTR [rsi]");                           // load one name byte
    emitter.instruction("inc rsi");                                             // advance the cursor
    emitter.instruction("xor rax, rdi");                                        // hash ^= byte
    emitter.instruction("imul rax, r8");                                        // hash *= prime
    emitter.instruction("dec rcx");                                             // consume one byte
    emitter.instruction("jmp __rt_extract_entry_mask_loop");
    emitter.label("__rt_extract_entry_mask_done");
    emitter.instruction("and rax, 63");                                         // isolate the mask bit index
    emitter.instruction("mov ecx, eax");                                        // keep the bit index in cl
    emitter.instruction("mov edi, 1");                                          // build the bit value
    emitter.instruction("shl rdi, cl");                                         // shift 1 by the bit index
    emitter.instruction("or r11, rdi");                                         // mark the name as accessed
    emitter.instruction("mov QWORD PTR [r10], r11");                            // publish the updated mask
    // -- the update path kept the old scope name: release our copy --
    emitter.instruction("mov eax, DWORD PTR [rbp - 104]");                      // reload the store-time lookup flags
    emitter.instruction(&format!("test eax, {FLAG_PRESENT}"));                  // an update kept the old name
    emitter.instruction("jz __rt_extract_entry_return1_nofree");                // an insert transferred the name to the scope
    emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                       // release the unused name copy
    emitter.instruction("call __rt_heap_free");
    emitter.label("__rt_extract_entry_return1_nofree");
    emitter.instruction("mov rax, 1");                                          // report one imported variable
    emitter.instruction("jmp __rt_extract_entry_epilogue");
    emitter.label("__rt_extract_entry_return0");
    emitter.instruction("xor eax, eax");                                        // report a skipped element
    emitter.instruction("jmp __rt_extract_entry_epilogue");
    emitter.label("__rt_extract_entry_return_neg1");
    emitter.instruction("mov rax, -1");                                         // report the $this guard
    emitter.label("__rt_extract_entry_epilogue");
    emitter.instruction("add rsp, 88");                                         // release the lookup slots
    emitter.instruction("pop r15");                                             // restore the prefix length register
    emitter.instruction("pop r14");                                             // restore the prefix pointer register
    emitter.instruction("pop r13");                                             // restore the flags register
    emitter.instruction("pop r12");                                             // restore the scope register
    emitter.instruction("pop rbx");                                             // restore the descriptor register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}
