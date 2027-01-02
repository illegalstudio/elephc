//! Purpose:
//! Emits the `__rt_valid_var_name` and `__rt_name_equals_literal` runtime helpers backing the
//! PHP builtin `extract()`, plus the shared constants and the target dispatcher for the whole
//! extract() helper surface (`extract_name.rs` and `extract_run.rs` emit the remaining helpers).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - The `extract()` lowering in `codegen::lower_inst::builtins::scope_builtins` (prefix guard).
//!
//! Key details:
//! - `__rt_valid_var_name` mirrors php-src's `php_valid_var_name` bitmap: the first byte is
//!   [a-zA-Z_\x80-\xff] and remaining bytes add [0-9]. The compiled php-src bitmap excludes
//!   0x7f even though its comment mentions \x7f-\xff, so this helper matches the bitmap.
//! - `__rt_name_equals_literal` is the allocation-free byte compare the entry walker uses for
//!   the `this` and `GLOBALS` guards.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Scope entry flag marking a heap-copied name owned by the scope (see `eval_scope.rs`).
pub(super) const FLAG_NAME_OWNED: i64 = 1 << 7;
/// Scope entry flag marking a scope-owned Mixed cell.
pub(super) const FLAG_OWNED: i64 = 1 << 4;
/// Scope entry flag marking a visible (present) name.
pub(super) const FLAG_PRESENT: i64 = 1;

/// `extract()` mode byte values, matching php-src ext/standard/php_array.h.
pub(super) const EXTR_OVERWRITE: i64 = 0;
pub(super) const EXTR_SKIP: i64 = 1;
pub(super) const EXTR_PREFIX_SAME: i64 = 2;
pub(super) const EXTR_PREFIX_ALL: i64 = 3;
pub(super) const EXTR_PREFIX_INVALID: i64 = 4;
pub(super) const EXTR_PREFIX_IF_EXISTS: i64 = 5;
pub(super) const EXTR_IF_EXISTS: i64 = 6;

/// Heap kind of a boxed Mixed cell.
pub(super) const KIND_MIXED: i64 = 5;
/// Heap kind of a packed (indexed) array container.
pub(super) const KIND_PACKED: i64 = 2;
/// Heap kind of a hash container.
pub(super) const KIND_HASH: i64 = 3;

/// Runtime value tags used while reducing payloads to concrete triples.
pub(super) const TAG_STRING: i64 = 1;
pub(super) const TAG_PACKED_ARRAY: i64 = 4;
pub(super) const TAG_HASH: i64 = 5;
pub(super) const TAG_NESTED_MIXED: i64 = 7;
pub(super) const TAG_REFERENCE: i64 = 11;

/// FNV-1a 64-bit offset basis mirroring the eval access-mask name hash in `sync_inventory.rs`.
pub(super) const EVAL_MASK_FNV_OFFSET: u64 = 0xcbf29ce484222325;
/// FNV-1a 64-bit prime mirroring the eval access-mask name hash in `sync_inventory.rs`.
pub(super) const EVAL_MASK_FNV_PRIME: u64 = 0x100000001b3;

/// Emits every extract() runtime helper for the host target.
pub fn emit_extract(emitter: &mut Emitter) {
    emit_valid_var_name(emitter);
    emit_name_equals_literal(emitter);
    super::extract_name::emit_extract_name_helpers(emitter);
    if emitter.target.arch == Arch::X86_64 {
        super::extract_run_x86::emit_extract_run_x86_64(emitter);
    } else {
        super::extract_run::emit_extract_run_aarch64(emitter);
    }
}

/// Emits `__rt_valid_var_name` for the host target.
fn emit_valid_var_name(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_valid_var_name_x86_64(emitter);
    } else {
        emit_valid_var_name_aarch64(emitter);
    }
}

/// Emits `__rt_name_equals_literal` for the host target.
fn emit_name_equals_literal(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_name_equals_literal_x86_64(emitter);
    } else {
        emit_name_equals_literal_aarch64(emitter);
    }
}

/// Emits the AArch64 `__rt_valid_var_name(x0=ptr, x1=len) -> x0=0/1`.
fn emit_valid_var_name_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: valid_var_name ---");
    emitter.label_global("__rt_valid_var_name");
    emitter.instruction("cbz x1, __rt_valid_var_name_no");                     // empty names are never valid identifiers
    emitter.instruction("ldrb w9, [x0]");                                      // load the first name byte
    emitter.instruction("cmp w9, #95");                                        // '_' is a valid first byte
    emitter.instruction("b.eq __rt_valid_var_name_rest");                      // proceed to the remaining bytes
    emitter.instruction("cmp w9, #65");                                        // below 'A' cannot start a name
    emitter.instruction("b.lo __rt_valid_var_name_no");
    emitter.instruction("cmp w9, #90");                                        // 'A'..'Z' are valid first bytes
    emitter.instruction("b.ls __rt_valid_var_name_rest");
    emitter.instruction("cmp w9, #97");                                        // 91..96 ([ \ ] ^ `) are invalid
    emitter.instruction("b.lo __rt_valid_var_name_no");
    emitter.instruction("cmp w9, #122");                                       // 'a'..'z' are valid first bytes
    emitter.instruction("b.ls __rt_valid_var_name_rest");
    emitter.instruction("cmp w9, #128");                                       // 123..127 ({ | } ~ DEL) are invalid
    emitter.instruction("b.lo __rt_valid_var_name_no");
    emitter.label("__rt_valid_var_name_rest");                                 // 128..255 are valid first bytes
    emitter.instruction("mov x10, #1");                                        // byte index starts past the first byte
    emitter.label("__rt_valid_var_name_loop");
    emitter.instruction("cmp x10, x1");                                        // have all remaining bytes matched?
    emitter.instruction("b.hs __rt_valid_var_name_yes");
    emitter.instruction("ldrb w9, [x0, x10]");                                 // load one remaining name byte
    emitter.instruction("cmp w9, #95");                                        // '_' is valid in remaining bytes
    emitter.instruction("b.eq __rt_valid_var_name_next");
    emitter.instruction("cmp w9, #65");                                        // below 'A' may still be a digit
    emitter.instruction("b.lo __rt_valid_var_name_digit");
    emitter.instruction("cmp w9, #90");                                        // 'A'..'Z' are valid
    emitter.instruction("b.ls __rt_valid_var_name_next");
    emitter.instruction("cmp w9, #97");                                        // 91..96 may still be a digit (they are not)
    emitter.instruction("b.lo __rt_valid_var_name_digit");
    emitter.instruction("cmp w9, #122");                                       // 'a'..'z' are valid
    emitter.instruction("b.ls __rt_valid_var_name_next");
    emitter.instruction("cmp w9, #128");                                       // 123..127 may still be a digit (they are not)
    emitter.instruction("b.lo __rt_valid_var_name_digit");
    emitter.instruction("b __rt_valid_var_name_next");                         // 128..255 are valid
    emitter.label("__rt_valid_var_name_digit");
    emitter.instruction("cmp w9, #48");                                        // below '0' is invalid
    emitter.instruction("b.lo __rt_valid_var_name_no");
    emitter.instruction("cmp w9, #57");                                        // '0'..'9' are valid remaining bytes
    emitter.instruction("b.ls __rt_valid_var_name_next");
    emitter.instruction("b __rt_valid_var_name_no");
    emitter.label("__rt_valid_var_name_next");
    emitter.instruction("add x10, x10, #1");                                   // advance to the next byte
    emitter.instruction("b __rt_valid_var_name_loop");
    emitter.label("__rt_valid_var_name_yes");
    emitter.instruction("mov x0, #1");                                         // report a valid identifier
    emitter.instruction("ret");
    emitter.label("__rt_valid_var_name_no");
    emitter.instruction("mov x0, #0");                                         // report an invalid identifier
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_name_equals_literal(x0, x1, x2, x3) -> x0=0/1` (leaf byte compare).
fn emit_name_equals_literal_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: name_equals_literal ---");
    emitter.label_global("__rt_name_equals_literal");
    emitter.instruction("cmp x1, x3");                                         // different lengths cannot match
    emitter.instruction("b.ne __rt_name_equals_literal_no");
    emitter.instruction("cbz x1, __rt_name_equals_literal_yes");               // two empty names are equal
    emitter.instruction("mov x9, #0");                                         // byte index
    emitter.label("__rt_name_equals_literal_loop");
    emitter.instruction("ldrb w10, [x0, x9]");                                 // load one candidate byte
    emitter.instruction("ldrb w11, [x2, x9]");                                 // load one literal byte
    emitter.instruction("cmp w10, w11");                                       // compare the pair
    emitter.instruction("b.ne __rt_name_equals_literal_no");
    emitter.instruction("add x9, x9, #1");                                     // advance the byte index
    emitter.instruction("cmp x9, x1");                                         // stop after the final byte
    emitter.instruction("b.lo __rt_name_equals_literal_loop");
    emitter.label("__rt_name_equals_literal_yes");
    emitter.instruction("mov x0, #1");                                         // report equality
    emitter.instruction("ret");
    emitter.label("__rt_name_equals_literal_no");
    emitter.instruction("mov x0, #0");                                         // report inequality
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_valid_var_name(rdi=ptr, rsi=len) -> rax=0/1`.
fn emit_valid_var_name_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: valid_var_name ---");
    emitter.label_global("__rt_valid_var_name");
    emitter.instruction("test rsi, rsi");                                       // empty names are never valid identifiers
    emitter.instruction("jz __rt_valid_var_name_no");
    emitter.instruction("movzx ecx, BYTE PTR [rdi]");                           // load the first name byte
    emitter.instruction("cmp ecx, 95");                                         // '_' is a valid first byte
    emitter.instruction("je __rt_valid_var_name_rest");
    emitter.instruction("cmp ecx, 65");                                         // below 'A' cannot start a name
    emitter.instruction("jb __rt_valid_var_name_no");
    emitter.instruction("cmp ecx, 90");                                         // 'A'..'Z' are valid first bytes
    emitter.instruction("jbe __rt_valid_var_name_rest");
    emitter.instruction("cmp ecx, 97");                                         // 91..96 are invalid
    emitter.instruction("jb __rt_valid_var_name_no");
    emitter.instruction("cmp ecx, 122");                                        // 'a'..'z' are valid first bytes
    emitter.instruction("jbe __rt_valid_var_name_rest");
    emitter.instruction("cmp ecx, 128");                                        // 123..127 are invalid
    emitter.instruction("jb __rt_valid_var_name_no");
    emitter.label("__rt_valid_var_name_rest");                                  // 128..255 are valid first bytes
    emitter.instruction("mov r8, 1");                                           // byte index starts past the first byte
    emitter.label("__rt_valid_var_name_loop");
    emitter.instruction("cmp r8, rsi");                                         // have all remaining bytes matched?
    emitter.instruction("jae __rt_valid_var_name_yes");
    emitter.instruction("movzx ecx, BYTE PTR [rdi + r8]");                      // load one remaining name byte
    emitter.instruction("cmp ecx, 95");                                         // '_' is valid in remaining bytes
    emitter.instruction("je __rt_valid_var_name_next");
    emitter.instruction("cmp ecx, 65");                                         // below 'A' may still be a digit
    emitter.instruction("jb __rt_valid_var_name_digit");
    emitter.instruction("cmp ecx, 90");                                         // 'A'..'Z' are valid
    emitter.instruction("jbe __rt_valid_var_name_next");
    emitter.instruction("cmp ecx, 97");                                         // 91..96 may still be a digit (they are not)
    emitter.instruction("jb __rt_valid_var_name_digit");
    emitter.instruction("cmp ecx, 122");                                        // 'a'..'z' are valid
    emitter.instruction("jbe __rt_valid_var_name_next");
    emitter.instruction("cmp ecx, 128");                                        // 123..127 may still be a digit (they are not)
    emitter.instruction("jb __rt_valid_var_name_digit");
    emitter.instruction("jmp __rt_valid_var_name_next");                        // 128..255 are valid
    emitter.label("__rt_valid_var_name_digit");
    emitter.instruction("cmp ecx, 48");                                         // below '0' is invalid
    emitter.instruction("jb __rt_valid_var_name_no");
    emitter.instruction("cmp ecx, 57");                                         // '0'..'9' are valid remaining bytes
    emitter.instruction("jbe __rt_valid_var_name_next");
    emitter.instruction("jmp __rt_valid_var_name_no");
    emitter.label("__rt_valid_var_name_next");
    emitter.instruction("add r8, 1");                                           // advance to the next byte
    emitter.instruction("jmp __rt_valid_var_name_loop");
    emitter.label("__rt_valid_var_name_yes");
    emitter.instruction("mov rax, 1");                                          // report a valid identifier
    emitter.instruction("ret");
    emitter.label("__rt_valid_var_name_no");
    emitter.instruction("xor eax, eax");                                        // report an invalid identifier
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_name_equals_literal(rdi, rsi, rdx, rcx) -> rax=0/1`.
fn emit_name_equals_literal_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: name_equals_literal ---");
    emitter.label_global("__rt_name_equals_literal");
    emitter.instruction("cmp rsi, rcx");                                        // different lengths cannot match
    emitter.instruction("jne __rt_name_equals_literal_no");
    emitter.instruction("test rsi, rsi");                                       // two empty names are equal
    emitter.instruction("jz __rt_name_equals_literal_yes");
    emitter.instruction("xor r8, r8");                                          // byte index
    emitter.label("__rt_name_equals_literal_loop");
    emitter.instruction("movzx r9d, BYTE PTR [rdi + r8]");                      // load one candidate byte
    emitter.instruction("movzx r10d, BYTE PTR [rdx + r8]");                     // load one literal byte
    emitter.instruction("cmp r9d, r10d");                                       // compare the pair
    emitter.instruction("jne __rt_name_equals_literal_no");
    emitter.instruction("add r8, 1");                                           // advance the byte index
    emitter.instruction("cmp r8, rsi");                                         // stop after the final byte
    emitter.instruction("jb __rt_name_equals_literal_loop");
    emitter.label("__rt_name_equals_literal_yes");
    emitter.instruction("mov rax, 1");                                          // report equality
    emitter.instruction("ret");
    emitter.label("__rt_name_equals_literal_no");
    emitter.instruction("xor eax, eax");                                        // report inequality
    emitter.instruction("ret");
}
