//! Purpose:
//! Emits the `__rt_fgetcsv` and `__rt_str_getcsv` runtime helpers, plus the
//! `array<string>` -> `array<mixed>` widening php's blank-record answer needs.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Both helpers are thin wrappers over `__rt_csv_parse` (`csv_parse.rs`), the php-src
//!   `php_fgetcsv()` port. This file owns only the line read, the EOF/blank split, and the
//!   widening, so the CSV state machine exists exactly once.
//! - `__rt_fgetcsv(fd, csv_opts, bound)` answers `0` at EOF, the sentinel `1` for a blank
//!   record, and otherwise an `array<string>` row. `__rt_str_getcsv(csv_opts, ptr, len)`
//!   answers the row or `0`. `__rt_csv_row_to_mixed` turns that `0` into php's `[null]`.
//! - `csv_opts = (esc << 16) | (enc << 8) | sep`; zero bytes select defaults
//!   (sep -> ',', enc -> '"', esc -> 0 means RFC 4180 doubling mode).

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits the CSV runtime family owned by this file plus the shared `__rt_csv_parse`.
pub fn emit_fgetcsv(emitter: &mut Emitter) {
    super::csv_parse::emit_csv_parse(emitter);
    if emitter.target.arch == Arch::X86_64 {
        emit_fgetcsv_linux_x86_64(emitter);
        emit_str_getcsv_x86_64(emitter);
        emit_csv_row_to_mixed_x86_64(emitter);
        emit_fgetcsv_row_to_mixed_x86_64(emitter);
        return;
    }
    emit_fgetcsv_aarch64(emitter);
    emit_str_getcsv_aarch64(emitter);
    emit_csv_row_to_mixed_aarch64(emitter);
    emit_fgetcsv_row_to_mixed_aarch64(emitter);
}
/// Emits `__rt_fgetcsv_row_to_mixed(x0 = eof_or_blank_or_row) -> array<mixed>|null: x0`.
///
/// `fgetcsv()` needs TWO "no row" answers where `str_getcsv()` needs one, because php-src
/// decides them in two different places. `PHP_FUNCTION(fgetcsv)` (ext/standard/file.c:1867)
/// answers `false` when `php_stream_get_line()` reports no line at all, and only then calls
/// `php_fgetcsv()`, whose own `NULL` — `first_field && bptr == line_end` at file.c:1939 — is a
/// BLANK LINE and becomes `php_bc_fgetcsv_empty_line()`, the one-element `[null]` array.
///
/// A single null pointer cannot carry both, so `__rt_fgetcsv` returns `0` for end of input and
/// the non-pointer sentinel `1` for a blank record. This helper is where the two separate again:
/// `0` passes straight through for `box_listing_or_false_result` to turn into `false`, and `1`
/// becomes the null pointer that the shared `__rt_csv_row_to_mixed` — `str_getcsv()`'s
/// substitution, unchanged — reads as "no record" and answers with `[null]`.
fn emit_fgetcsv_row_to_mixed_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv_row_to_mixed ---");
    emitter.label_global("__rt_fgetcsv_row_to_mixed");

    emitter.instruction("cbz x0, __rt_fgetcsv_row_to_mixed_eof");               // 0 = end of input: php answers false
    emitter.instruction("cmp x0, #1");                                          // 1 = the blank-record sentinel
    emitter.instruction("b.ne __rt_fgetcsv_row_to_mixed_row");                  // branch to __rt_fgetcsv_row_to_mixed_row
    emitter.instruction("mov x0, #0");                                          // a blank record IS php_fgetcsv()'s NULL
    emitter.label("__rt_fgetcsv_row_to_mixed_row");
    emitter.instruction("b __rt_csv_row_to_mixed");                             // tail call: [null], or the widened row

    emitter.label("__rt_fgetcsv_row_to_mixed_eof");
    emitter.instruction("ret");                                                 // x0 is already the null pointer
}

/// x86_64 form of [`emit_fgetcsv_row_to_mixed_aarch64`]:
/// `__rt_fgetcsv_row_to_mixed(rdi = eof_or_blank_or_row) -> array<mixed>|null: rax`.
fn emit_fgetcsv_row_to_mixed_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv_row_to_mixed ---");
    emitter.label_global("__rt_fgetcsv_row_to_mixed");

    emitter.instruction("test rdi, rdi");                                       // test the flag or mask
    emitter.instruction("jz __rt_fgetcsv_row_to_mixed_x_eof");                  // 0 = end of input: php answers false
    emitter.instruction("cmp rdi, 1");                                          // 1 = the blank-record sentinel
    emitter.instruction("jne __rt_fgetcsv_row_to_mixed_x_row");                 // branch to __rt_fgetcsv_row_to_mixed_x_row
    emitter.instruction("xor edi, edi");                                        // a blank record IS php_fgetcsv()'s NULL
    emitter.label("__rt_fgetcsv_row_to_mixed_x_row");
    emitter.instruction("jmp __rt_csv_row_to_mixed");                           // tail call: [null], or the widened row

    emitter.label("__rt_fgetcsv_row_to_mixed_x_eof");
    emitter.instruction("xor eax, eax");                                        // the result register carries the null pointer
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits `__rt_csv_row_to_mixed(x0 = row_or_null) -> array<mixed>: x0`.
///
/// php-src's `php_fgetcsv()` returns NO ARRAY for a blank record and both of its callers —
/// `PHP_FUNCTION(str_getcsv)` in `ext/standard/string.c` and `PHP_FUNCTION(fgetcsv)` in
/// `ext/standard/file.c` — replace it with `php_bc_fgetcsv_empty_line()`, a one-element array
/// holding `null`. This helper is that substitution, and it is also where the row widens from
/// string slots to boxed `Mixed` cells.
///
/// The widening is the whole point, and it is not decoration: writing the null SENTINEL into a
/// string slot is INERT, because a `array<string>` element has no way to read back as null —
/// the container was well formed and only the READS lied, so `var_dump()` kept printing
/// `string(0) ""`. A boxed cell carries runtime value tag 8 (canonical PHP null), which every
/// Mixed reader already understands.
///
/// Ownership: `__rt_array_to_mixed` TRANSFERS each owned field string into its box rather than
/// copying it, and `__rt_array_push_int` stores the fresh box pointer without retaining it, so
/// the row owns exactly one reference to every cell either way.
fn emit_csv_row_to_mixed_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: csv_row_to_mixed ---");
    emitter.label_global("__rt_csv_row_to_mixed");

    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // save fp/lr and reserve one spill slot
    emitter.instruction("add x29, sp, #0");                                     // compute the address or sum
    emitter.instruction("cbz x0, __rt_csv_row_to_mixed_empty");                 // no record: build php's [null] instead
    emitter.instruction("mov x1, #1");                                          // parsed rows hold 16-byte string ptr/len pairs
    emitter.instruction("bl __rt_array_to_mixed");                              // transfer the owned fields into boxed Mixed cells
    emitter.instruction("b __rt_csv_row_to_mixed_return");                      // branch to __rt_csv_row_to_mixed_return

    // -- php_bc_fgetcsv_empty_line(): one element, holding null --
    emitter.label("__rt_csv_row_to_mixed_empty");
    emitter.instruction("mov x0, #1");                                          // capacity 1
    emitter.instruction("mov x1, #8");                                          // boxed Mixed cells are pointer-sized
    emitter.instruction("bl __rt_array_new");                                   // call __rt_array_new
    emitter.instruction("str x0, [sp, #16]");                                   // hold the row across the box allocation
    emitter.instruction("mov x0, #8");                                          // runtime value tag 8 = canonical PHP null
    emitter.instruction("mov x1, #0");                                          // canonical null has no low payload word
    emitter.instruction("mov x2, #0");                                          // canonical null has no high payload word
    emitter.instruction("bl __rt_mixed_from_value");                            // x0 = owned boxed null
    emitter.instruction("mov x1, x0");                                          // the box transfers into the row
    emitter.instruction("ldr x0, [sp, #16]");                                   // the row again
    emitter.instruction("bl __rt_array_push_int");                              // store the cell pointer without retaining it
    emit_stamp_mixed_value_type_aarch64(emitter);

    emitter.label("__rt_csv_row_to_mixed_return");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore the saved pair
    emitter.instruction("ret");                                                 // return to the caller
}

/// Stamps the indexed array in `x0` as holding boxed `Mixed` cells (runtime value_type 7).
///
/// `__rt_array_push_int` specializes a freshly empty array to SCALAR slots, so the tag has to be
/// written after the push, not before.
fn emit_stamp_mixed_value_type_aarch64(emitter: &mut Emitter) {
    emitter.instruction("ldr x9, [x0, #-8]");                                   // the packed array kind word
    emitter.instruction("mov x10, #0x80ff");                                    // preserve heap kind and the persistent COW flag
    emitter.instruction("and x9, x9, x10");                                     // clear the scalar value_type push_int just stamped
    emitter.instruction("mov x10, #7");                                         // runtime value_type 7 = boxed Mixed
    emitter.instruction("lsl x10, x10, #8");                                    // into the packed kind word's tag lane
    emitter.instruction("orr x9, x9, x10");                                     // combine the bit fields
    emitter.instruction("str x9, [x0, #-8]");                                   // move the value
}

/// x86_64 form of [`emit_csv_row_to_mixed_aarch64`]:
/// `__rt_csv_row_to_mixed(rdi = row_or_null) -> array<mixed>: rax`.
///
/// `__rt_mixed_from_value` takes its TAG IN RAX here, not in `rdi`: the runtime helpers do not
/// share one x86_64 convention, and reading this one as System V would box the row pointer as if
/// it were a tag.
fn emit_csv_row_to_mixed_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: csv_row_to_mixed ---");
    emitter.label_global("__rt_csv_row_to_mixed");

    emitter.instruction("push rbp");                                            // preserve the register on the stack
    emitter.instruction("mov rbp, rsp");                                        // move the value
    emitter.instruction("sub rsp, 16");                                         // one spill slot, keeping rsp 16-byte aligned
    emitter.instruction("test rdi, rdi");                                       // test the flag or mask
    emitter.instruction("jz __rt_csv_row_to_mixed_x_empty");                    // no record: build php's [null] instead
    emitter.instruction("mov esi, 1");                                          // parsed rows hold 16-byte string ptr/len pairs
    emitter.instruction("call __rt_array_to_mixed");                            // transfer the owned fields into boxed Mixed cells
    emitter.instruction("jmp __rt_csv_row_to_mixed_x_return");                  // branch to __rt_csv_row_to_mixed_x_return

    // -- php_bc_fgetcsv_empty_line(): one element, holding null --
    emitter.label("__rt_csv_row_to_mixed_x_empty");
    emitter.instruction("mov edi, 1");                                          // capacity 1
    emitter.instruction("mov esi, 8");                                          // boxed Mixed cells are pointer-sized
    emitter.instruction("call __rt_array_new");                                 // call __rt_array_new
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // hold the row across the box allocation
    emitter.instruction("mov eax, 8");                                          // runtime value tag 8 = canonical PHP null, IN RAX
    emitter.instruction("xor edi, edi");                                        // canonical null has no low payload word
    emitter.instruction("xor esi, esi");                                        // canonical null has no high payload word
    emitter.instruction("call __rt_mixed_from_value");                          // rax = owned boxed null
    emitter.instruction("mov rsi, rax");                                        // the box transfers into the row
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the row again
    emitter.instruction("call __rt_array_push_int");                            // store the cell pointer without retaining it
    // The x86_64 kind word carries the heap MARKER in its high half, and `__rt_decref_array`
    // refuses to touch an allocation whose marker does not match — it reads the word as a
    // foreign/static pointer and returns without freeing. Masking with `0x80ff` alone wiped that
    // marker, so this `[null]` array was UNFREEABLE on x86_64 while AArch64, which has no such
    // marker, stayed clean: measured, `fgetcsv()` over blank lines leaked two blocks per record
    // there and none here. `str_getcsv("")` reaches this same arm. `__rt_array_to_mixed` preserves
    // the marker exactly this way, which is why the widened rows never showed the defect.
    emitter.instruction("mov r10, QWORD PTR [rax - 8]");                        // the packed array kind word
    emitter.instruction("mov r11, r10");                                        // copy it so the heap marker can be preserved
    emitter.instruction("and r10, 0x80ff");                                     // preserve heap kind and the persistent COW flag
    emitter.instruction("and r11, -65536");                                     // preserve the x86_64 heap marker bits
    emitter.instruction("or r10, r11");                                         // recombine the marker with the low metadata
    emitter.instruction("or r10, 0x700");                                       // runtime value_type 7 = boxed Mixed
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // move the value

    emitter.label("__rt_csv_row_to_mixed_x_return");
    emitter.instruction("leave");                                               // leave operation
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits `__rt_str_getcsv(x0 = csv_opts, x1 = ptr, x2 = len) -> array<string>|null: x0`.
///
/// `str_getcsv()` is `php_fgetcsv()` over the WHOLE subject: a newline between enclosures — and
/// a newline inside an unenclosed field — is ordinary data, and only a terminator at the very end
/// is structural. That rule lives in `__rt_csv_parse` (`csv_parse.rs`), the single php-src port
/// both CSV builtins share; this wrapper only moves the packed control word into the parser's
/// fourth argument and spells string mode as `fd = -1`.
///
/// The parser assembles every field in its own scratch block, so the subject is never mutated and
/// the argument may stay a read-only literal.
fn emit_str_getcsv_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_getcsv ---");
    emitter.label_global("__rt_str_getcsv");

    emitter.instruction("mov x3, x0");                                          // packed controls move to the parser's fourth argument
    emitter.instruction("mov x0, x1");                                          // record pointer
    emitter.instruction("mov x1, x2");                                          // record length
    emitter.instruction("mov x2, #-1");                                         // string mode: no stream to pull continuation lines from
    emitter.instruction("b __rt_csv_parse");                                    // tail call: the parser owns the whole record
}

/// ARM64 variant of `__rt_fgetcsv`.
///
/// Signature: `__rt_fgetcsv(fd: x0, csv_opts: x1, bound: x2) -> eof_or_blank_or_row: x0`.
/// Returns `0` on EOF (PHP false), the sentinel `1` for a BLANK LINE (php's `[null]` record,
/// which is not EOF), otherwise an `array<string>` of owned fields. The row is widened to
/// `array<mixed>` by `__rt_fgetcsv_row_to_mixed`.
///
/// `bound` is php's `$length + 1` (the `fgets()` bound, `0` = unbounded); `__rt_csv_parse`
/// reads any continuation line whole, exactly like `php_fgetcsv()` does.
fn emit_fgetcsv_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");

    emitter.instruction("sub sp, sp, #48");                                     // reserve the fd/controls/line spills and frame linkage
    emitter.instruction("stp x29, x30, [sp, #32]");                             // keep frame pointer and return address ABOVE the locals
    emitter.instruction("add x29, sp, #0");                                     // compute the address or sum
    emitter.instruction("stp x0, x1, [sp, #0]");                                // keep the stream fd and the packed controls
    emitter.instruction("mov x1, x2");                                          // the caller's first-line bound
    emitter.instruction("bl __rt_fgets");                                       // x1 = line ptr, x2 = line len
    emitter.instruction("cbz x2, __rt_fgetcsv_eof");                            // nothing read at all is EOF
    emitter.instruction("str x1, [sp, #16]");                                   // keep the record line for its release
    emitter.instruction("mov x0, x1");                                          // record pointer
    emitter.instruction("mov x1, x2");                                          // record length
    emitter.instruction("ldp x2, x3, [sp, #0]");                                // stream fd and packed controls
    emitter.instruction("bl __rt_csv_parse");                                   // parse the record, pulling continuation lines
    emitter.instruction("str x0, [sp, #24]");                                   // keep the parsed row across the release
    emitter.instruction("ldr x0, [sp, #16]");                                   // the consumed record line
    emitter.instruction("bl __rt_heap_free_safe");                              // release it when it is owned heap storage
    emitter.instruction("ldr x0, [sp, #24]");                                   // the parsed row, or 0 for a blank record
    emitter.instruction("cbnz x0, __rt_fgetcsv_ret");                           // a real row is the answer
    emitter.instruction("mov x0, #1");                                          // sentinel 1: a blank record, not EOF
    emitter.instruction("b __rt_fgetcsv_ret");                                  // branch to __rt_fgetcsv_ret
    emitter.label("__rt_fgetcsv_eof");
    emitter.instruction("mov x0, #0");                                          // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the fgetcsv frame
    emitter.instruction("ret");                                                 // return to the caller
}

/// x86_64 form of [`emit_str_getcsv_aarch64`]:
/// `__rt_str_getcsv(rdi = csv_opts, rsi = ptr, rdx = len) -> array<string>|null: rax`.
fn emit_str_getcsv_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_getcsv ---");
    emitter.label_global("__rt_str_getcsv");

    emitter.instruction("mov rcx, rdi");                                        // packed controls move to the parser's fourth argument
    emitter.instruction("mov rdi, rsi");                                        // record pointer
    emitter.instruction("mov rsi, rdx");                                        // record length
    emitter.instruction("mov rdx, -1");                                         // string mode: no stream to pull continuation lines from
    emitter.instruction("jmp __rt_csv_parse");                                  // tail call: the parser owns the whole record
}

/// x86_64 form of [`emit_fgetcsv_aarch64`]:
/// `__rt_fgetcsv(rdi = fd, rsi = csv_opts, rdx = bound) -> eof_or_blank_or_row: rax`.
fn emit_fgetcsv_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fgetcsv ---");
    emitter.label_global("__rt_fgetcsv");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the fgetcsv frame
    emitter.instruction("sub rsp, 48");                                         // aligned fd/controls/line spills
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the stream fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the packed controls
    emitter.instruction("mov rsi, rdx");                                        // the caller's first-line bound
    emitter.instruction("call __rt_fgets");                                     // rax = line ptr, rdx = line len
    emitter.instruction("test rdx, rdx");                                       // was anything read?
    emitter.instruction("jz __rt_fgetcsv_eof_x86");                             // nothing read at all is EOF
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the record line for its release
    emitter.instruction("mov rdi, rax");                                        // record pointer
    emitter.instruction("mov rsi, rdx");                                        // record length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 8]");                        // stream fd
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // packed controls
    emitter.instruction("call __rt_csv_parse");                                 // parse the record, pulling continuation lines
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the parsed row across the release
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the consumed record line
    emitter.instruction("call __rt_heap_free_safe");                            // release it when it is owned heap storage
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // the parsed row, or 0 for a blank record
    emitter.instruction("test rax, rax");                                       // did the record hold any field?
    emitter.instruction("jnz __rt_fgetcsv_ret_x86");                            // a real row is the answer
    emitter.instruction("mov eax, 1");                                          // sentinel 1: a blank record, not EOF
    emitter.instruction("jmp __rt_fgetcsv_ret_x86");                            // branch to __rt_fgetcsv_ret_x86
    emitter.label("__rt_fgetcsv_eof_x86");
    emitter.instruction("xor eax, eax");                                        // a null row is what the caller boxes as false
    emitter.label("__rt_fgetcsv_ret_x86");
    emitter.instruction("leave");                                               // release the fgetcsv frame
    emitter.instruction("ret");                                                 // return to the caller
}
