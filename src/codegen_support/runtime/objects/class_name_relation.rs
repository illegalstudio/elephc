//! Purpose:
//! Emits the `__rt_class_name_relation` runtime helper that answers PHP's
//! `is_a($name, $target, true)` / `is_subclass_of($name, $target)` for a
//! string class-name subject whose value is only known at run time.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::managed` via
//!   `crate::codegen_support::runtime::objects`.
//! - `crate::codegen::lower_inst::builtins::types` for dynamic string subjects.
//!
//! Key details:
//! - The subject name is resolved through the `_classes_by_name` table; an
//!   unknown name answers 0 even for the self comparison (`is_a("Ghost",
//!   "Ghost", true)` is false in PHP).
//! - `is_a` counts the subject itself; `is_subclass_of` does not.
//! - The hierarchy walk uses `_class_parent_ids` (root = -1, absent = -2) and
//!   compares each ancestor's name from `_class_name_entries` against the
//!   target with `__rt_strcasecmp`. Interfaces are not consulted.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// class_name_relation: is the named class the target class or a descendant?
/// x86_64:  rdi = name ptr, rsi = name len, rdx = target ptr, rcx = target len,
///          r8 = exclude_self (is_subclass_of), r9 = allow_string
///          -> rax = 1/0
/// AArch64: x0 = name ptr, x1 = name len, x2 = target ptr, x3 = target len,
///          x4 = exclude_self, x5 = allow_string -> x0 = 1/0
pub fn emit_class_name_relation(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_class_name_relation_x86_64(emitter);
        return;
    }
    emit_class_name_relation_aarch64(emitter);
}

fn emit_class_name_relation_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: class_name_relation (x86_64) ---");
    emitter.label_global("__rt_class_name_relation");
    emitter.instruction("push rbp");
    emitter.instruction("mov rbp, rsp");
    emitter.instruction("sub rsp, 112");
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");   // name ptr
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");  // name len
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");  // target ptr
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");  // target len
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");   // exclude_self
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");   // allow_string

    // A string subject is only consulted when allow_string is set.
    emitter.instruction("cmp QWORD PTR [rbp - 48], 0");
    emitter.instruction("je __rt_cnr_false");

    // Scan _classes_by_name (32-byte entries: name_ptr, name_len, class_id, obj_size).
    abi::emit_symbol_address(emitter, "r10", "_classes_by_name_count");
    emitter.instruction("mov r10, QWORD PTR [r10]");       // entry count
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");  // count
    abi::emit_symbol_address(emitter, "r10", "_classes_by_name");
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");  // cursor
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");    // index
    emitter.label("__rt_cnr_scan");
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");
    emitter.instruction("cmp QWORD PTR [rbp - 72], r10");
    emitter.instruction("jae __rt_cnr_false");             // exhausted without a match
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");   // stored name len
    emitter.instruction("cmp r11, QWORD PTR [rbp - 16]");
    emitter.instruction("jne __rt_cnr_skip");              // length mismatch
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");  // save index
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");
    emitter.instruction("mov rdx, QWORD PTR [r10]");
    emitter.instruction("mov rcx, r11");
    emitter.instruction("call __rt_strcasecmp");
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");  // restore index
    emitter.instruction("test rax, rax");
    emitter.instruction("je __rt_cnr_hit");
    emitter.label("__rt_cnr_skip");
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");
    emitter.instruction("add r10, 32");
    emitter.instruction("mov QWORD PTR [rbp - 64], r10");
    emitter.instruction("add QWORD PTR [rbp - 72], 1");
    emitter.instruction("jmp __rt_cnr_scan");

    emitter.label("__rt_cnr_hit");
    emitter.instruction("mov r10, QWORD PTR [rbp - 64]");
    emitter.instruction("mov r10, QWORD PTR [r10 + 16]");  // class_id
    emitter.instruction("mov QWORD PTR [rbp - 96], r10");  // subject class id

    // is_a counts the subject itself.
    emitter.instruction("cmp QWORD PTR [rbp - 40], 0");
    emitter.instruction("jne __rt_cnr_walk");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");
    emitter.instruction("call __rt_strcasecmp");
    emitter.instruction("test rax, rax");
    emitter.instruction("je __rt_cnr_true");

    // Walk the parent chain comparing each ancestor's name.
    emitter.label("__rt_cnr_walk");
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");   // guard
    emitter.label("__rt_cnr_parent_loop");
    emitter.instruction("mov r10, QWORD PTR [rbp - 104]");
    emitter.instruction("cmp r10, 100000");
    emitter.instruction("jae __rt_cnr_false");             // cycle guard
    emitter.instruction("add QWORD PTR [rbp - 104], 1");
    emitter.instruction("mov r10, QWORD PTR [rbp - 96]");  // current class id
    abi::emit_symbol_address(emitter, "r11", "_class_parent_ids");
    emitter.instruction("mov r11, QWORD PTR [r11 + r10 * 8]"); // parent id
    emitter.instruction("test r11, r11");
    emitter.instruction("js __rt_cnr_false");              // -1 root / -2 absent
    abi::emit_symbol_address(emitter, "r10", "_class_name_count");
    emitter.instruction("cmp r11, QWORD PTR [r10]");
    emitter.instruction("jae __rt_cnr_false");             // unknown id
    emitter.instruction("mov QWORD PTR [rbp - 96], r11");  // current = parent
    abi::emit_symbol_address(emitter, "r10", "_class_name_entries");
    emitter.instruction("mov rax, r11");
    emitter.instruction("shl rax, 4");                       // parent id * 16
    emitter.instruction("add r10, rax");
    emitter.instruction("mov r11, QWORD PTR [r10]");         // parent name ptr
    emitter.instruction("mov QWORD PTR [rbp - 80], r11");
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");     // parent name len
    emitter.instruction("cmp r11, QWORD PTR [rbp - 32]");
    emitter.instruction("jne __rt_cnr_parent_loop");       // length mismatch
    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");  // save index
    emitter.instruction("mov rdi, QWORD PTR [rbp - 80]");
    emitter.instruction("mov rsi, r11");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");
    emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");
    emitter.instruction("call __rt_strcasecmp");
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");  // restore index
    emitter.instruction("test rax, rax");
    emitter.instruction("je __rt_cnr_true");
    emitter.instruction("jmp __rt_cnr_parent_loop");

    emitter.label("__rt_cnr_true");
    emitter.instruction("mov rax, 1");
    emitter.instruction("mov rsp, rbp");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
    emitter.label("__rt_cnr_false");
    emitter.instruction("xor rax, rax");
    emitter.instruction("mov rsp, rbp");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");
}
fn emit_class_name_relation_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: class_name_relation (aarch64) ---");
    emitter.label_global("__rt_class_name_relation");
    emitter.instruction("sub sp, sp, #112");
    emitter.instruction("stp x29, x30, [sp, #0]");
    emitter.instruction("mov x29, sp");
    emitter.instruction("str x0, [sp, #16]");   // name ptr
    emitter.instruction("str x1, [sp, #24]");   // name len
    emitter.instruction("str x2, [sp, #32]");   // target ptr
    emitter.instruction("str x3, [sp, #40]");   // target len
    emitter.instruction("str x4, [sp, #48]");   // exclude_self
    emitter.instruction("str x5, [sp, #56]");   // allow_string

    emitter.instruction("ldr x9, [sp, #56]");
    emitter.instruction("cbz x9, __rt_cnr_false_a");

    abi::emit_symbol_address(emitter, "x9", "_classes_by_name_count");
    emitter.instruction("ldr x9, [x9]");
    emitter.instruction("str x9, [sp, #64]");   // count
    abi::emit_symbol_address(emitter, "x10", "_classes_by_name");
    emitter.instruction("str x10, [sp, #72]");  // cursor
    emitter.instruction("mov x11, #0");         // index
    emitter.label("__rt_cnr_scan_a");
    emitter.instruction("ldr x9, [sp, #64]");
    emitter.instruction("cmp x11, x9");
    emitter.instruction("b.ge __rt_cnr_false_a");
    emitter.instruction("ldr x10, [sp, #72]");
    emitter.instruction("ldr x13, [x10, #8]");  // stored name len
    emitter.instruction("ldr x2, [sp, #24]");
    emitter.instruction("cmp x13, x2");
    emitter.instruction("b.ne __rt_cnr_skip_a");
    emitter.instruction("str x11, [sp, #88]");  // save index
    emitter.instruction("ldr x1, [sp, #16]");
    emitter.instruction("ldr x2, [sp, #24]");
    emitter.instruction("ldr x3, [x10]");
    emitter.instruction("mov x4, x13");
    emitter.instruction("bl __rt_strcasecmp");
    emitter.instruction("ldr x11, [sp, #88]");
    emitter.instruction("cmp x0, #0");
    emitter.instruction("b.eq __rt_cnr_hit_a");
    emitter.label("__rt_cnr_skip_a");
    emitter.instruction("ldr x10, [sp, #72]");
    emitter.instruction("add x10, x10, #32");
    emitter.instruction("str x10, [sp, #72]");
    emitter.instruction("add x11, x11, #1");
    emitter.instruction("b __rt_cnr_scan_a");

    emitter.label("__rt_cnr_hit_a");
    emitter.instruction("ldr x10, [sp, #72]");
    emitter.instruction("ldr x10, [x10, #16]");  // class_id
    emitter.instruction("str x10, [sp, #96]");   // subject class id

    emitter.instruction("ldr x9, [sp, #48]");
    emitter.instruction("cbnz x9, __rt_cnr_walk_a");
    emitter.instruction("ldr x1, [sp, #16]");
    emitter.instruction("ldr x2, [sp, #24]");
    emitter.instruction("ldr x3, [sp, #32]");
    emitter.instruction("ldr x4, [sp, #40]");
    emitter.instruction("bl __rt_strcasecmp");
    emitter.instruction("cmp x0, #0");
    emitter.instruction("b.eq __rt_cnr_true_a");

    emitter.label("__rt_cnr_walk_a");
    emitter.instruction("mov x14, #0");         // guard
    emitter.label("__rt_cnr_parent_loop_a");
    emitter.instruction("cmp x14, #100000");
    emitter.instruction("b.ge __rt_cnr_false_a");
    emitter.instruction("add x14, x14, #1");
    emitter.instruction("ldr x10, [sp, #96]");
    abi::emit_symbol_address(emitter, "x11", "_class_parent_ids");
    emitter.instruction("ldr x11, [x11, x10, lsl #3]");
    emitter.instruction("cmp x11, #0");
    emitter.instruction("b.lt __rt_cnr_false_a");
    abi::emit_symbol_address(emitter, "x10", "_class_name_count");
    emitter.instruction("ldr x10, [x10]");
    emitter.instruction("cmp x11, x10");
    emitter.instruction("b.hs __rt_cnr_false_a");
    emitter.instruction("str x11, [sp, #96]");
    abi::emit_symbol_address(emitter, "x10", "_class_name_entries");
    emitter.instruction("lsl x12, x11, #4");                  // x11 * 16
    emitter.instruction("ldr x12, [x10, x12]");               // parent name ptr
    emitter.instruction("ldr x13, [x10, x12, #8]");           // parent name len
    emitter.instruction("ldr x2, [sp, #40]");
    emitter.instruction("cmp x13, x2");
    emitter.instruction("b.ne __rt_cnr_parent_loop_a");
    emitter.instruction("str x11, [sp, #88]");
    emitter.instruction("mov x1, x12");
    emitter.instruction("mov x2, x13");
    emitter.instruction("ldr x3, [sp, #32]");
    emitter.instruction("ldr x4, [sp, #40]");
    emitter.instruction("bl __rt_strcasecmp");
    emitter.instruction("ldr x11, [sp, #88]");
    emitter.instruction("cmp x0, #0");
    emitter.instruction("b.eq __rt_cnr_true_a");
    emitter.instruction("b __rt_cnr_parent_loop_a");

    emitter.label("__rt_cnr_true_a");
    emitter.instruction("mov x0, #1");
    emitter.instruction("ldp x29, x30, [sp, #0]");
    emitter.instruction("add sp, sp, #112");
    emitter.instruction("ret");
    emitter.label("__rt_cnr_false_a");
    emitter.instruction("mov x0, #0");
    emitter.instruction("ldp x29, x30, [sp, #0]");
    emitter.instruction("add sp, sp, #112");
    emitter.instruction("ret");
}
