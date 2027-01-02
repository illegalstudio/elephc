//! Purpose:
//! Emits the `__rt_compact_arg`, `__rt_compact_value`, `__rt_compact_warn_undefined` and
//! `__rt_compact_warn_arg_type` runtime helpers backing the PHP builtin `compact()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - The `compact()` lowering in `codegen::lower_inst::builtins::scope_builtins`.
//!
//! Key details:
//! - The lookup matrix mirrors php-src ext/standard/array.c `php_compact_var`: a string argument
//!   reads the named variable from the current scope (missing names warn "Undefined variable
//!   $name" and are skipped, `this` is skipped silently outside object context), an array
//!   argument recurses over its VALUES with the top-level argument position, and any other type
//!   warns "Argument #N must be string or array of strings, <type> given".
//! - Found variables are imported as VALUE copies: the scope cell is reduced to a concrete
//!   triple through `__rt_extract_deref` and re-boxed, so later writes to the variable (or to a
//!   reference it belongs to) never mutate the compact() result, matching php-src's
//!   `ZVAL_DEREF` + `Z_TRY_ADDREF_P` copy.
//! - Recursion is bounded by a depth guard that raises php-src's "Recursion detected" Error;
//!   php-src detects cycles through the GC recursion flag, which elephc's container model does
//!   not carry, so the guard also stops pathologically deep (acyclic) nesting.
//! - `__rt_compact_arg` returns the result hash because `__rt_hash_set` may reallocate it.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::extract::{FLAG_PRESENT, TAG_HASH, TAG_NESTED_MIXED, TAG_STRING};

/// Maximum nesting depth before the recursion guard raises php-src's Error.
const COMPACT_MAX_DEPTH: i64 = 64;

/// Byte length of the "Warning: Undefined variable $" diagnostic prefix.
const UNDEFINED_VARIABLE_PREFIX_LEN: usize = "Warning: Undefined variable $".len();
/// Byte length of the "Warning: compact(): Argument #" diagnostic prefix.
const COMPACT_ARG_PREFIX_LEN: usize = "Warning: compact(): Argument #".len();
/// Byte length of the " must be string or array of strings, " diagnostic middle fragment.
const COMPACT_ARG_MID_LEN: usize = " must be string or array of strings, ".len();
/// Byte length of the " given\n" diagnostic suffix.
const COMPACT_ARG_SUFFIX_LEN: usize = " given\n".len();
/// Byte length of the "Recursion detected" Error message.
const COMPACT_RECURSION_MSG_LEN: usize = "Recursion detected".len();

/// Emits every compact() runtime helper for the host target.
pub fn emit_compact(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_compact_x86_64(emitter);
    } else {
        emit_compact_aarch64(emitter);
    }
}

// ---------------------------------------------------------------------------
// AArch64
// ---------------------------------------------------------------------------

/// Emits the AArch64 compact() helper surface.
fn emit_compact_aarch64(emitter: &mut Emitter) {
    emit_compact_arg_aarch64(emitter);
    emit_compact_value_aarch64(emitter);
    emit_warn_undefined_aarch64(emitter);
    emit_warn_arg_type_aarch64(emitter);
}

/// Emits the AArch64 `__rt_compact_arg(x0=scope, x1=hash, x2=tag, x3=lo, x4=hi, x5=pos) -> x0=hash`.
fn emit_compact_arg_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_arg ---");
    emitter.label_global("__rt_compact_arg");
    // -- frame: descriptor [0..56), saved frame linkage [64..80) --
    emitter.instruction("sub sp, sp, #80");
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame linkage across the walk
    emitter.instruction("add x29, sp, #64");
    emitter.instruction("str x0, [sp]");                                        // descriptor scope handle
    emitter.instruction("str x1, [sp, #8]");                                    // descriptor result hash
    emitter.instruction("str x2, [sp, #16]");                                   // descriptor runtime tag
    emitter.instruction("str x3, [sp, #24]");                                   // descriptor low payload word
    emitter.instruction("str x4, [sp, #32]");                                   // descriptor high payload word
    emitter.instruction("str x5, [sp, #40]");                                   // descriptor argument position
    emitter.instruction("str xzr, [sp, #48]");                                  // recursion depth starts at zero
    emitter.instruction("mov x0, sp");                                          // pass the descriptor address
    emitter.instruction("bl __rt_compact_value");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame linkage
    emitter.instruction("add sp, sp, #80");
    emitter.instruction("ret");                                                 // return the (possibly reallocated) hash
}

/// Emits the AArch64 `__rt_compact_value(x0=desc) -> x0=hash` recursive walker.
fn emit_compact_value_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_value ---");
    emitter.label_global("__rt_compact_value");
    // -- frame: iteration state [0..48), sub-descriptor [48..104), saved registers [112..192) --
    emitter.instruction("sub sp, sp, #192");
    emitter.instruction("stp x29, x30, [sp, #176]");                             // save frame linkage
    emitter.instruction("add x29, sp, #176");
    emitter.instruction("stp x19, x20, [sp, #112]");                             // preserve descriptor and scope
    emitter.instruction("stp x21, x22, [sp, #128]");                             // preserve hash and position
    emitter.instruction("stp x23, x24, [sp, #144]");                             // preserve depth and tag
    emitter.instruction("stp x25, x26, [sp, #160]");                             // preserve low and high payload words
    emitter.instruction("mov x19, x0");                                         // keep the descriptor address
    emitter.instruction("ldr x20, [x19]");                                      // load the scope handle
    emitter.instruction("ldr x21, [x19, #8]");                                  // load the result hash
    emitter.instruction("ldr x22, [x19, #40]");                                 // load the argument position
    emitter.instruction("ldr x23, [x19, #48]");                                 // load the recursion depth
    emitter.instruction("ldr x24, [x19, #16]");                                 // load the runtime tag
    emitter.instruction("ldr x25, [x19, #24]");                                 // load the low payload word
    emitter.instruction("ldr x26, [x19, #32]");                                 // load the high payload word

    // -- recursion guard: php-src raises Error("Recursion detected") --
    emitter.instruction(&format!("cmp x23, #{COMPACT_MAX_DEPTH}"));
    emitter.instruction("b.le __rt_compact_value_depth_ok");
    super::value_error::emit_throw_static_message_aarch64(
        emitter,
        "_spl_error_class_id",
        "_diag_compact_recursion_msg",
        COMPACT_RECURSION_MSG_LEN,
    );
    emitter.label("__rt_compact_value_depth_ok");

    // -- dispatch on the runtime tag --
    emitter.instruction(&format!("cmp x24, #{TAG_STRING}"));                    // string arguments name a variable
    emitter.instruction("b.eq __rt_compact_value_string");
    emitter.instruction("cmp x24, #4");                                         // tag 4 walks a packed container
    emitter.instruction("b.eq __rt_compact_value_packed");
    emitter.instruction(&format!("cmp x24, #{TAG_HASH}"));                      // tag 5 walks a hash container
    emitter.instruction("b.eq __rt_compact_value_hash");
    emitter.instruction("b __rt_compact_value_warn_type");

    // -- string argument: look the name up in the current scope --
    emitter.label("__rt_compact_value_string");
    emitter.instruction("mov x0, x20");                                         // pass the scope handle
    emitter.instruction("mov x1, x25");                                         // pass the name pointer
    emitter.instruction("mov x2, x26");                                         // pass the name length
    emitter.instruction("add x3, sp, #48");                                     // out cell slot
    emitter.instruction("add x4, sp, #56");                                     // out flags slot
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // read the named variable from the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("ldr w9, [sp, #56]");                                   // load the lookup flags
    emitter.instruction(&format!("tst w9, #{FLAG_PRESENT}"));                   // does the name exist?
    emitter.instruction("b.eq __rt_compact_value_string_missing");
    emitter.instruction("ldr x9, [sp, #48]");                                   // load the scope cell
    emitter.instruction("cbnz x9, __rt_compact_value_string_found");
    emitter.label("__rt_compact_value_string_missing");
    emitter.instruction("mov x0, x25");                                         // $this is skipped silently (no object context)
    emitter.instruction("mov x1, x26");
    abi::emit_symbol_address(emitter, "x2", "_extract_this_name");
    emitter.instruction("mov x3, #4");
    emitter.instruction("bl __rt_name_equals_literal");
    emitter.instruction("cbnz x0, __rt_compact_value_return");
    emitter.instruction("mov x0, x25");                                         // warn about the undefined variable
    emitter.instruction("mov x1, x26");
    emitter.instruction("bl __rt_compact_warn_undefined");
    emitter.instruction("b __rt_compact_value_return");
    emitter.label("__rt_compact_value_string_found");
    emitter.instruction(&format!("mov x0, #{TAG_NESTED_MIXED}"));               // reduce the scope cell to a concrete triple
    emitter.instruction("mov x1, x9");
    emitter.instruction("mov x2, #0");
    emitter.instruction("bl __rt_extract_deref");                               // x0=tag, x1=lo, x2=hi
    emitter.instruction("bl __rt_mixed_from_value");                            // box a fresh value copy (retains the payload)
    emitter.instruction("str x0, [sp, #48]");                                   // keep the fresh cell
    emitter.instruction("mov x0, x21");                                         // pass the result hash
    emitter.instruction("mov x1, x25");                                         // pass the name pointer as the key
    emitter.instruction("mov x2, x26");                                         // pass the name length as the key
    emitter.instruction("ldr x3, [sp, #48]");                                   // pass the fresh cell
    emitter.instruction("mov x4, #0");                                          // boxed cells carry no high word
    emitter.instruction(&format!("mov x5, #{TAG_NESTED_MIXED}"));               // store the value as a boxed Mixed cell
    emitter.instruction("bl __rt_hash_set");                                    // x0 = possibly reallocated hash
    emitter.instruction("mov x21, x0");                                         // keep the current hash
    emitter.instruction("b __rt_compact_value_return");

    // -- packed array argument: recurse over each element value --
    emitter.label("__rt_compact_value_packed");
    emitter.instruction("ldr x9, [x25]");                                       // load the element count
    emitter.instruction("str x9, [sp, #8]");                                    // keep the loop bound
    emitter.instruction("ldr x9, [x25, #16]");                                  // load the element stride
    emitter.instruction("str x9, [sp, #16]");                                   // keep the stride
    emitter.instruction("ldr x9, [x25, #-8]");                                  // load the packed kind word
    emitter.instruction("lsr x9, x9, #8");                                      // shift the value_type lane down
    emitter.instruction("and x9, x9, #0x7f");                                   // isolate the element value_type tag
    emitter.instruction("str x9, [sp, #24]");                                   // keep the value_type tag
    emitter.instruction("str xzr, [sp, #32]");                                  // element index starts at zero
    emitter.label("__rt_compact_value_packed_loop");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the element index
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the loop bound
    emitter.instruction("cmp x9, x10");                                         // stop after the final element
    emitter.instruction("b.hs __rt_compact_value_return");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the element stride
    emitter.instruction("madd x11, x9, x10, x25");                              // address = container + index * stride
    emitter.instruction("add x11, x11, #24");                                   // skip the packed array header
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the value_type tag
    emitter.instruction(&format!("cmp x9, #{TAG_NESTED_MIXED}"));               // value_type 7 slots hold boxed cells
    emitter.instruction("b.eq __rt_compact_value_pe_cell");
    emitter.instruction(&format!("cmp x9, #{TAG_STRING}"));                     // value_type 1 slots hold (ptr, len) pairs
    emitter.instruction("b.eq __rt_compact_value_pe_string");
    emitter.instruction("ldr x1, [x11]");                                       // raw slots load one payload word
    emitter.instruction("mov x2, #0");                                          // raw slots carry no high word
    emitter.instruction("mov x0, x9");                                          // the value_type tag is the runtime tag
    emitter.instruction("b __rt_compact_value_pe_deref");
    emitter.label("__rt_compact_value_pe_string");
    emitter.instruction("ldr x1, [x11]");                                       // load the string pointer
    emitter.instruction("ldr x2, [x11, #8]");                                   // load the string length
    emitter.instruction(&format!("mov x0, #{TAG_STRING}"));                     // the runtime tag is string
    emitter.instruction("b __rt_compact_value_pe_deref");
    emitter.label("__rt_compact_value_pe_cell");
    emitter.instruction("ldr x1, [x11]");                                       // load the boxed cell pointer
    emitter.instruction(&format!("mov x0, #{TAG_NESTED_MIXED}"));               // present the slot as a boxed payload
    emitter.instruction("mov x2, #0");
    emitter.label("__rt_compact_value_pe_deref");
    emitter.instruction("bl __rt_extract_deref");                               // reduce to a concrete (tag, lo, hi)
    emitter.instruction("b __rt_compact_value_recurse");

    // -- hash array argument: recurse over each entry value --
    emitter.label("__rt_compact_value_hash");
    emitter.instruction("str xzr, [sp]");                                       // cursor 0 starts a fresh walk
    emitter.label("__rt_compact_value_hash_loop");
    emitter.instruction("mov x0, x25");                                         // pass the hash container
    emitter.instruction("ldr x1, [sp]");                                        // pass the resume cursor
    emitter.instruction("bl __rt_hash_iter_next");
    emitter.instruction("cmp x0, #-1");                                         // the done sentinel ends the walk
    emitter.instruction("b.eq __rt_compact_value_return");
    emitter.instruction("str x0, [sp]");                                        // keep the next cursor
    emitter.instruction("mov x0, x5");                                          // present the entry value tag
    emitter.instruction("mov x1, x3");                                          // present the entry value low word
    emitter.instruction("mov x2, x4");                                          // present the entry value high word
    emitter.instruction("bl __rt_extract_deref");                               // reduce to a concrete (tag, lo, hi)

    // -- shared recursion step: walk one reduced element value --
    emitter.label("__rt_compact_value_recurse");
    emitter.instruction("str x20, [sp, #48]");                                  // sub-descriptor scope handle
    emitter.instruction("str x21, [sp, #56]");                                  // sub-descriptor current hash
    emitter.instruction("str x0, [sp, #64]");                                   // sub-descriptor element tag
    emitter.instruction("str x1, [sp, #72]");                                   // sub-descriptor element low word
    emitter.instruction("str x2, [sp, #80]");                                   // sub-descriptor element high word
    emitter.instruction("str x22, [sp, #88]");                                  // sub-descriptor argument position
    emitter.instruction("add x9, x23, #1");                                     // sub-descriptor depth + 1
    emitter.instruction("str x9, [sp, #96]");
    emitter.instruction("add x0, sp, #48");                                     // pass the sub-descriptor address
    emitter.instruction("bl __rt_compact_value");                               // x0 = possibly reallocated hash
    emitter.instruction("mov x21, x0");                                         // keep the current hash
    emitter.instruction("cmp x24, #4");                                         // packed walks continue their loop
    emitter.instruction("b.eq __rt_compact_value_packed_advance");
    emitter.instruction("b __rt_compact_value_hash_loop");
    emitter.label("__rt_compact_value_packed_advance");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the packed element index
    emitter.instruction("add x9, x9, #1");                                      // advance the packed element index
    emitter.instruction("str x9, [sp, #32]");
    emitter.instruction("b __rt_compact_value_packed_loop");

    // -- any other type warns and is skipped --
    emitter.label("__rt_compact_value_warn_type");
    emitter.instruction("mov x0, x22");                                         // pass the argument position
    emitter.instruction("mov x1, x24");                                         // pass the runtime tag
    emitter.instruction("bl __rt_compact_warn_arg_type");
    emitter.label("__rt_compact_value_return");
    emitter.instruction("mov x0, x21");                                         // return the current hash
    emitter.instruction("ldp x25, x26, [sp, #160]");
    emitter.instruction("ldp x23, x24, [sp, #144]");
    emitter.instruction("ldp x21, x22, [sp, #128]");
    emitter.instruction("ldp x19, x20, [sp, #112]");
    emitter.instruction("ldp x29, x30, [sp, #176]");
    emitter.instruction("add sp, sp, #192");
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_compact_warn_undefined(x0=name_ptr, x1=name_len)` warning.
fn emit_warn_undefined_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_warn_undefined ---");
    emitter.label_global("__rt_compact_warn_undefined");
    emitter.instruction("sub sp, sp, #48");                                     // reserve the warning frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame linkage across the fragments
    emitter.instruction("add x29, sp, #32");
    emitter.instruction("str x0, [sp]");                                        // keep the name pointer
    emitter.instruction("str x1, [sp, #8]");                                    // keep the name length
    abi::emit_symbol_address(emitter, "x1", "_diag_undefined_variable_prefix");
    emitter.instruction(&format!("mov x2, #{UNDEFINED_VARIABLE_PREFIX_LEN}"));  // pass the prefix length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the warning prefix
    emitter.instruction("ldr x1, [sp]");                                        // reload the name pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the name length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the variable name
    abi::emit_symbol_address(emitter, "x1", "_diag_undefined_variable_suffix");
    emitter.instruction("mov x2, #1");                                          // pass the newline length
    emitter.instruction("bl __rt_diag_warning");                                // flush the warning line
    emitter.instruction("ldp x29, x30, [sp, #32]");
    emitter.instruction("add sp, sp, #48");
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_compact_warn_arg_type(x0=pos, x1=tag)` warning.
fn emit_warn_arg_type_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_warn_arg_type ---");
    emitter.label_global("__rt_compact_warn_arg_type");
    emitter.instruction("sub sp, sp, #64");                                     // reserve the warning frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame linkage across the fragments
    emitter.instruction("add x29, sp, #48");
    emitter.instruction("str x0, [sp]");                                        // keep the argument position
    emitter.instruction("str x1, [sp, #8]");                                    // keep the runtime tag
    emitter.instruction("str x19, [sp, #16]");                                  // preserve the caller's x19
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x19, [x9]");                                       // snapshot the concat scratch cursor
    emitter.instruction("str x19, [sp, #24]");                                  // keep the cursor across itoa
    abi::emit_symbol_address(emitter, "x1", "_diag_compact_arg_prefix");
    emitter.instruction(&format!("mov x2, #{COMPACT_ARG_PREFIX_LEN}"));         // pass the prefix length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the warning prefix
    emitter.instruction("ldr x0, [sp]");                                        // reload the argument position
    emitter.instruction("bl __rt_itoa");                                        // x1 = digits pointer, x2 = digits length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the position digits
    emitter.instruction("ldr x19, [sp, #24]");                                  // reload the concat scratch cursor
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("str x19, [x9]");                                       // restore the concat scratch cursor
    abi::emit_symbol_address(emitter, "x1", "_diag_compact_arg_mid");
    emitter.instruction(&format!("mov x2, #{COMPACT_ARG_MID_LEN}"));            // pass the middle length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the middle fragment
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the runtime tag
    emitter.instruction("cmp x9, #0");                                          // tag 0 = int
    emitter.instruction("b.eq __rt_compact_warn_type_int");
    emitter.instruction("cmp x9, #2");                                          // tag 2 = float
    emitter.instruction("b.eq __rt_compact_warn_type_float");
    emitter.instruction("cmp x9, #3");                                          // tag 3 = bool
    emitter.instruction("b.eq __rt_compact_warn_type_bool");
    emitter.instruction("cmp x9, #6");                                          // tag 6 = object
    emitter.instruction("b.eq __rt_compact_warn_type_object");
    emitter.instruction("cmp x9, #8");                                          // tag 8 = null
    emitter.instruction("b.eq __rt_compact_warn_type_null");
    emitter.instruction("cmp x9, #9");                                          // tag 9 = resource
    emitter.instruction("b.eq __rt_compact_warn_type_resource");
    emitter.instruction("cmp x9, #10");                                         // tag 10 = callable
    emitter.instruction("b.eq __rt_compact_warn_type_callable");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_unknown");
    emitter.instruction("mov x2, #7");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_int");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_int");
    emitter.instruction("mov x2, #3");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_float");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_float");
    emitter.instruction("mov x2, #5");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_bool");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_bool");
    emitter.instruction("mov x2, #4");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_object");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_object");
    emitter.instruction("mov x2, #6");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_null");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_null");
    emitter.instruction("mov x2, #4");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_resource");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_resource");
    emitter.instruction("mov x2, #8");
    emitter.instruction("b __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_callable");
    abi::emit_symbol_address(emitter, "x1", "_diag_type_callable");
    emitter.instruction("mov x2, #8");
    emitter.label("__rt_compact_warn_type_emit");
    emitter.instruction("bl __rt_diag_warning_fragment");                       // emit the type name
    abi::emit_symbol_address(emitter, "x1", "_diag_compact_arg_suffix");
    emitter.instruction(&format!("mov x2, #{COMPACT_ARG_SUFFIX_LEN}"));         // pass the suffix length
    emitter.instruction("bl __rt_diag_warning");                                // flush the warning line
    emitter.instruction("ldr x19, [sp, #16]");                                  // restore the caller's x19
    emitter.instruction("ldp x29, x30, [sp, #48]");
    emitter.instruction("add sp, sp, #64");
    emitter.instruction("ret");
}

// ---------------------------------------------------------------------------
// x86_64 (System V AMD64)
// ---------------------------------------------------------------------------

/// Emits the x86_64 compact() helper surface.
fn emit_compact_x86_64(emitter: &mut Emitter) {
    emit_compact_arg_x86_64(emitter);
    emit_compact_value_x86_64(emitter);
    emit_warn_undefined_x86_64(emitter);
    emit_warn_arg_type_x86_64(emitter);
}

/// Emits the x86_64 `__rt_compact_arg(rdi=scope, rsi=hash, rdx=tag, rcx=lo, r8=hi, r9=pos) -> rax=hash`.
fn emit_compact_arg_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_arg ---");
    emitter.label_global("__rt_compact_arg");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 64");                                         // reserve the descriptor, keeping calls aligned
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                        // descriptor scope handle
    emitter.instruction("mov QWORD PTR [rbp - 48], rsi");                        // descriptor result hash
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                        // descriptor runtime tag
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                        // descriptor low payload word
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                         // descriptor high payload word
    emitter.instruction("mov QWORD PTR [rbp - 16], r9");                         // descriptor argument position
    emitter.instruction("mov QWORD PTR [rbp - 8], 0");                           // recursion depth starts at zero
    emitter.instruction("lea rdi, [rbp - 56]");                                 // pass the descriptor address
    emitter.instruction("call __rt_compact_value");
    emitter.instruction("add rsp, 64");                                         // release the descriptor
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");                                                 // return the (possibly reallocated) hash
}

/// Emits the x86_64 `__rt_compact_value(rdi=desc) -> rax=hash` recursive walker.
fn emit_compact_value_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_value ---");
    emitter.label_global("__rt_compact_value");
    // -- frame: saved registers [rbp-8..rbp-48), state [rbp-56..rbp-88), sub-descriptor [rbp-144..rbp-88) --
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the descriptor address
    emitter.instruction("push r12");                                            // preserve the scope handle
    emitter.instruction("push r13");                                            // preserve the result hash
    emitter.instruction("push r14");                                            // preserve the argument position
    emitter.instruction("push r15");                                            // preserve the recursion depth
    emitter.instruction("sub rsp, 168");                                        // reserve state and the sub-descriptor; 8(rbp)+40(pushes)+168 = 216 ≡ 8 mod 16, so every call site is SysV-aligned
    emitter.instruction("mov rbx, rdi");                                        // keep the descriptor address
    emitter.instruction("mov r12, QWORD PTR [rbx]");                            // load the scope handle
    emitter.instruction("mov r13, QWORD PTR [rbx + 8]");                        // load the result hash
    emitter.instruction("mov r14, QWORD PTR [rbx + 40]");                       // load the argument position
    emitter.instruction("mov r15, QWORD PTR [rbx + 48]");                       // load the recursion depth
    emitter.instruction("mov rax, QWORD PTR [rbx + 16]");                       // load the runtime tag
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the runtime tag
    emitter.instruction("mov rax, QWORD PTR [rbx + 24]");                       // load the low payload word
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep the low payload word
    emitter.instruction("mov rax, QWORD PTR [rbx + 32]");                       // load the high payload word
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // keep the high payload word

    // -- recursion guard: php-src raises Error("Recursion detected") --
    emitter.instruction(&format!("cmp r15, {COMPACT_MAX_DEPTH}"));
    emitter.instruction("jle __rt_compact_value_depth_ok");
    // The inline throw path reserves 24 more bytes (push rbp + sub rsp, 16), which is 8 mod
    // 16: pad 8 so this path's calls stay SysV-aligned like the rest of the frame (sub rsp, 168
    // makes the main frame 216 ≡ 8 mod 16 with the entry residue).
    emitter.instruction("sub rsp, 8");
    super::value_error::emit_throw_static_message_x86_64(
        emitter,
        "_spl_error_class_id",
        "_diag_compact_recursion_msg",
        COMPACT_RECURSION_MSG_LEN,
    );
    emitter.label("__rt_compact_value_depth_ok");

    // -- dispatch on the runtime tag --
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the runtime tag
    emitter.instruction(&format!("cmp rax, {TAG_STRING}"));                     // string arguments name a variable
    emitter.instruction("je __rt_compact_value_string");
    emitter.instruction("cmp rax, 4");                                          // tag 4 walks a packed container
    emitter.instruction("je __rt_compact_value_packed");
    emitter.instruction(&format!("cmp rax, {TAG_HASH}"));                       // tag 5 walks a hash container
    emitter.instruction("je __rt_compact_value_hash");
    emitter.instruction("jmp __rt_compact_value_warn_type");

    // -- string argument: look the name up in the current scope --
    emitter.label("__rt_compact_value_string");
    emitter.instruction("mov rdi, r12");                                        // pass the scope handle
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // pass the name pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 72]");                       // pass the name length
    emitter.instruction("lea rcx, [rbp - 80]");                                 // out cell slot
    emitter.instruction("lea r8, [rbp - 88]");                                  // out flags slot
    abi::emit_call_label(emitter, &emitter.target.extern_symbol("__elephc_eval_scope_get")); // read the named variable from the dynamic scope (C symbol: platform-prefixed)
    emitter.instruction("mov eax, DWORD PTR [rbp - 88]");                       // load the lookup flags
    emitter.instruction(&format!("test eax, {FLAG_PRESENT}"));                  // does the name exist?
    emitter.instruction("jz __rt_compact_value_string_missing");
    emitter.instruction("cmp QWORD PTR [rbp - 80], 0");                         // load the scope cell
    emitter.instruction("jne __rt_compact_value_string_found");
    emitter.label("__rt_compact_value_string_missing");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // $this is skipped silently (no object context)
    emitter.instruction("mov rsi, QWORD PTR [rbp - 72]");
    abi::emit_symbol_address(emitter, "rdx", "_extract_this_name");
    emitter.instruction("mov rcx, 4");
    emitter.instruction("call __rt_name_equals_literal");
    emitter.instruction("test rax, rax");
    emitter.instruction("jnz __rt_compact_value_return");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // warn about the undefined variable
    emitter.instruction("mov rsi, QWORD PTR [rbp - 72]");
    emitter.instruction("call __rt_compact_warn_undefined");
    emitter.instruction("jmp __rt_compact_value_return");
    emitter.label("__rt_compact_value_string_found");
    emitter.instruction(&format!("mov rax, {TAG_NESTED_MIXED}"));               // reduce the scope cell to a concrete triple
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");
    emitter.instruction("xor edx, edx");
    emitter.instruction("call __rt_extract_deref");                             // rax=tag, rdi=lo, rdx=hi
    emitter.instruction("mov rsi, rdx");                                        // __rt_mixed_from_value takes the high word in rsi
    emitter.instruction("call __rt_mixed_from_value");                          // box a fresh value copy (retains the payload)
    emitter.instruction("mov QWORD PTR [rbp - 80], rax");                       // keep the fresh cell
    emitter.instruction("mov rdi, r13");                                        // pass the result hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 64]");                       // pass the name pointer as the key
    emitter.instruction("mov rdx, QWORD PTR [rbp - 72]");                       // pass the name length as the key
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // pass the fresh cell
    emitter.instruction("xor r8d, r8d");                                        // boxed cells carry no high word
    emitter.instruction(&format!("mov r9, {TAG_NESTED_MIXED}"));                // store the value as a boxed Mixed cell
    emitter.instruction("call __rt_hash_set");                                  // rax = possibly reallocated hash
    emitter.instruction("mov r13, rax");                                        // keep the current hash
    emitter.instruction("jmp __rt_compact_value_return");

    // -- packed array argument: recurse over each element value --
    emitter.label("__rt_compact_value_packed");
    emitter.instruction("mov r11, QWORD PTR [rbp - 64]");                       // load the container pointer
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // load the element count
    emitter.instruction("mov QWORD PTR [rbp - 96], rax");                       // keep the loop bound
    emitter.instruction("mov rax, QWORD PTR [r11 + 16]");                       // load the element stride
    emitter.instruction("mov QWORD PTR [rbp - 104], rax");                      // keep the stride
    emitter.instruction("mov rax, QWORD PTR [r11 - 8]");                        // load the packed kind word
    emitter.instruction("shr rax, 8");                                          // shift the value_type lane down
    emitter.instruction("and rax, 0x7f");                                       // isolate the element value_type tag
    emitter.instruction("mov QWORD PTR [rbp - 112], rax");                      // keep the value_type tag
    emitter.instruction("mov QWORD PTR [rbp - 120], 0");                        // element index starts at zero
    emitter.label("__rt_compact_value_packed_loop");
    emitter.instruction("mov rax, QWORD PTR [rbp - 120]");                      // reload the element index
    emitter.instruction("cmp rax, QWORD PTR [rbp - 96]");                       // stop after the final element
    emitter.instruction("jae __rt_compact_value_return");
    emitter.instruction("mov r10, QWORD PTR [rbp - 104]");                      // reload the element stride
    emitter.instruction("mov r11, QWORD PTR [rbp - 120]");                      // reload the element index
    emitter.instruction("imul r11, r10");                                       // index * stride
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");                       // reload the container pointer
    emitter.instruction("lea r11, [r10 + r11 + 24]");                           // element address past the header
    emitter.instruction("mov rax, QWORD PTR [rbp - 112]");                      // reload the value_type tag
    emitter.instruction(&format!("cmp rax, {TAG_NESTED_MIXED}"));               // value_type 7 slots hold boxed cells
    emitter.instruction("je __rt_compact_value_pe_cell");
    emitter.instruction(&format!("cmp rax, {TAG_STRING}"));                     // value_type 1 slots hold (ptr, len) pairs
    emitter.instruction("je __rt_compact_value_pe_string");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // raw slots load one payload word
    emitter.instruction("xor edx, edx");                                        // raw slots carry no high word
    emitter.instruction("jmp __rt_compact_value_pe_deref");                     // the value_type tag stays in rax
    emitter.label("__rt_compact_value_pe_string");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the string pointer
    emitter.instruction("mov rdx, QWORD PTR [r11 + 8]");                        // load the string length
    emitter.instruction(&format!("mov rax, {TAG_STRING}"));                     // the runtime tag is string
    emitter.instruction("jmp __rt_compact_value_pe_deref");
    emitter.label("__rt_compact_value_pe_cell");
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // load the boxed cell pointer
    emitter.instruction(&format!("mov rax, {TAG_NESTED_MIXED}"));               // present the slot as a boxed payload
    emitter.instruction("xor edx, edx");
    emitter.label("__rt_compact_value_pe_deref");
    emitter.instruction("call __rt_extract_deref");                             // reduce to a concrete (tag, lo, hi)
    emitter.instruction("jmp __rt_compact_value_recurse");

    // -- hash array argument: recurse over each entry value --
    emitter.label("__rt_compact_value_hash");
    emitter.instruction("mov QWORD PTR [rbp - 128], 0");                        // cursor 0 starts a fresh walk
    emitter.label("__rt_compact_value_hash_loop");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // pass the hash container
    emitter.instruction("mov rsi, QWORD PTR [rbp - 128]");                      // pass the resume cursor
    emitter.instruction("call __rt_hash_iter_next");
    emitter.instruction("cmp rax, -1");                                         // the done sentinel ends the walk
    emitter.instruction("je __rt_compact_value_return");
    emitter.instruction("mov QWORD PTR [rbp - 128], rax");                      // keep the next cursor
    emitter.instruction("mov rax, r9");                                         // present the entry value tag
    emitter.instruction("mov rdi, rcx");                                        // present the entry value low word
    emitter.instruction("mov rdx, r8");                                         // present the entry value high word
    emitter.instruction("call __rt_extract_deref");                             // reduce to a concrete (tag, lo, hi)

    // -- shared recursion step: walk one reduced element value --
    emitter.label("__rt_compact_value_recurse");
    emitter.instruction("mov QWORD PTR [rbp - 192], r12");                      // sub-descriptor scope handle
    emitter.instruction("mov QWORD PTR [rbp - 184], r13");                      // sub-descriptor current hash
    emitter.instruction("mov QWORD PTR [rbp - 176], rax");                      // sub-descriptor element tag
    emitter.instruction("mov QWORD PTR [rbp - 168], rdi");                      // sub-descriptor element low word
    emitter.instruction("mov QWORD PTR [rbp - 160], rdx");                      // sub-descriptor element high word
    emitter.instruction("mov QWORD PTR [rbp - 152], r14");                      // sub-descriptor argument position
    emitter.instruction("lea rax, [r15 + 1]");                                  // sub-descriptor depth + 1
    emitter.instruction("mov QWORD PTR [rbp - 144], rax");
    emitter.instruction("lea rdi, [rbp - 192]");                                // pass the sub-descriptor address
    emitter.instruction("call __rt_compact_value");                             // rax = possibly reallocated hash
    emitter.instruction("mov r13, rax");                                        // keep the current hash
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the runtime tag
    emitter.instruction("cmp rax, 4");                                          // packed walks continue their loop
    emitter.instruction("je __rt_compact_value_packed_advance");
    emitter.instruction("jmp __rt_compact_value_hash_loop");
    emitter.label("__rt_compact_value_packed_advance");
    emitter.instruction("add QWORD PTR [rbp - 120], 1");                        // advance the packed element index
    emitter.instruction("jmp __rt_compact_value_packed_loop");

    // -- any other type warns and is skipped --
    emitter.label("__rt_compact_value_warn_type");
    emitter.instruction("mov rdi, r14");                                        // pass the argument position
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // pass the runtime tag
    emitter.instruction("call __rt_compact_warn_arg_type");
    emitter.label("__rt_compact_value_return");
    emitter.instruction("mov rax, r13");                                        // return the current hash
    emitter.instruction("add rsp, 168");                                        // release state and the sub-descriptor
    emitter.instruction("pop r15");                                             // restore the depth register
    emitter.instruction("pop r14");                                             // restore the position register
    emitter.instruction("pop r13");                                             // restore the hash register
    emitter.instruction("pop r12");                                             // restore the scope register
    emitter.instruction("pop rbx");                                             // restore the descriptor register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_compact_warn_undefined(rdi=name_ptr, rsi=name_len)` warning.
fn emit_warn_undefined_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_warn_undefined ---");
    emitter.label_global("__rt_compact_warn_undefined");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 16");                                         // reserve the name slots, keeping calls aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the name pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the name length
    abi::emit_symbol_address(emitter, "rdi", "_diag_undefined_variable_prefix");
    emitter.instruction(&format!("mov esi, {UNDEFINED_VARIABLE_PREFIX_LEN}"));  // pass the prefix length
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the warning prefix
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the name pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the name length
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the variable name
    abi::emit_symbol_address(emitter, "rdi", "_diag_undefined_variable_suffix");
    emitter.instruction("mov esi, 1");                                          // pass the newline length
    emitter.instruction("call __rt_diag_warning");                              // flush the warning line
    emitter.instruction("add rsp, 16");                                         // release the name slots
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_compact_warn_arg_type(rdi=pos, rsi=tag)` warning.
fn emit_warn_arg_type_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: compact_warn_arg_type ---");
    emitter.label_global("__rt_compact_warn_arg_type");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the concat cursor across itoa
    emitter.instruction("sub rsp, 24");                                         // reserve the argument slots, keeping calls aligned
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // keep the argument position
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // keep the runtime tag
    abi::emit_load_symbol_to_reg(emitter, "rbx", "_concat_off", 0);             // snapshot the concat scratch cursor
    abi::emit_symbol_address(emitter, "rdi", "_diag_compact_arg_prefix");
    emitter.instruction(&format!("mov esi, {COMPACT_ARG_PREFIX_LEN}"));         // pass the prefix length
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the warning prefix
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the argument position
    emitter.instruction("call __rt_itoa");                                      // rax = digits pointer, rdx = digits length
    emitter.instruction("mov rdi, rax");                                        // pass the digits pointer
    emitter.instruction("mov rsi, rdx");                                        // pass the digits length
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the position digits
    abi::emit_store_reg_to_symbol(emitter, "rbx", "_concat_off", 0);            // restore the concat scratch cursor
    abi::emit_symbol_address(emitter, "rdi", "_diag_compact_arg_mid");
    emitter.instruction(&format!("mov esi, {COMPACT_ARG_MID_LEN}"));            // pass the middle length
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the middle fragment
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the runtime tag
    emitter.instruction("cmp rax, 0");                                          // tag 0 = int
    emitter.instruction("je __rt_compact_warn_type_int");
    emitter.instruction("cmp rax, 2");                                          // tag 2 = float
    emitter.instruction("je __rt_compact_warn_type_float");
    emitter.instruction("cmp rax, 3");                                          // tag 3 = bool
    emitter.instruction("je __rt_compact_warn_type_bool");
    emitter.instruction("cmp rax, 6");                                          // tag 6 = object
    emitter.instruction("je __rt_compact_warn_type_object");
    emitter.instruction("cmp rax, 8");                                          // tag 8 = null
    emitter.instruction("je __rt_compact_warn_type_null");
    emitter.instruction("cmp rax, 9");                                          // tag 9 = resource
    emitter.instruction("je __rt_compact_warn_type_resource");
    emitter.instruction("cmp rax, 10");                                         // tag 10 = callable
    emitter.instruction("je __rt_compact_warn_type_callable");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_unknown");
    emitter.instruction("mov esi, 7");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_int");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_int");
    emitter.instruction("mov esi, 3");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_float");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_float");
    emitter.instruction("mov esi, 5");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_bool");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_bool");
    emitter.instruction("mov esi, 4");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_object");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_object");
    emitter.instruction("mov esi, 6");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_null");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_null");
    emitter.instruction("mov esi, 4");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_resource");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_resource");
    emitter.instruction("mov esi, 8");
    emitter.instruction("jmp __rt_compact_warn_type_emit");
    emitter.label("__rt_compact_warn_type_callable");
    abi::emit_symbol_address(emitter, "rdi", "_diag_type_callable");
    emitter.instruction("mov esi, 8");
    emitter.label("__rt_compact_warn_type_emit");
    emitter.instruction("call __rt_diag_warning_fragment");                     // emit the type name
    abi::emit_symbol_address(emitter, "rdi", "_diag_compact_arg_suffix");
    emitter.instruction(&format!("mov esi, {COMPACT_ARG_SUFFIX_LEN}"));         // pass the suffix length
    emitter.instruction("call __rt_diag_warning");                              // flush the warning line
    emitter.instruction("add rsp, 24");                                         // release the argument slots
    emitter.instruction("pop rbx");                                             // restore the concat cursor register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}
