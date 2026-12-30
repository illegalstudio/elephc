//! Purpose:
//! Applies a closed-program proof that managed owner retirement cannot execute PHP.
//!
//! Called from:
//! - Compiler program-data emission and the bounded cleanup entry points.
//!
//! Key details:
//! - The compiler supplies the semantic proof; unknown or open programs remain protected.
//! - Only exact managed-owner dispatchers qualify, never arbitrary cleanup callbacks.
//! - Direct calls retain the original dispatcher, GC hooks and pending exception state.

use crate::{abi, Arch, Emitter};

/// Program-owned policy word, zero only for an executable with no PHP cleanup callbacks.
const CALLBACKS: &str = "_memoir_release_callbacks";
/// Shared normal-return adapter for authenticated, nonthrowing owner retirement.
const DIRECT: &str = "__rt_cleanup_release_direct";

/// Emits the host's conservative semantic policy alongside its program metadata.
pub fn append_policy(out: &mut String, cannot_call_php: bool) {
    out.push_str(&format!(".p2align 3\n.globl {CALLBACKS}\n{CALLBACKS}:\n    .quad {}\n", u8::from(!cannot_call_php)));
}

/// Selects only original managed-owner release callbacks when the program proof permits it.
pub fn emit_gate(emitter: &mut impl Emitter, prefix: &str) {
    if emitter.cdylib_boundary() || emitter.phpext_output() {
        return;
    }
    let protected = format!("{prefix}_protected");
    let direct = format!("{prefix}_direct");
    let scratch = if emitter.arch() == Arch::AArch64 { "x9" } else { "r9" };
    let callback = abi::int_arg_reg_name(emitter, 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, CALLBACKS, 0);
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("cbnz {scratch}, {protected}"));           // open programs retain the original exception boundary
    } else {
        emitter.instruction(&format!("test {scratch}, {scratch}"));             // only an explicit closed-program proof permits direct retirement
        emitter.instruction(&format!("jne {protected}"));                       // unknown and callback-capable programs stay protected
    }
    for entry in [
        "__rt_decref_any", "__rt_decref_mixed", "__rt_decref_hash",
        "__rt_decref_object", "__rt_decref_array",
        "__rt_callable_descriptor_release", "__rt_reference_cell_release",
    ] {
        abi::emit_symbol_address(emitter, scratch, entry);
        if emitter.arch() == Arch::AArch64 {
            emitter.instruction(&format!("cmp {callback}, {scratch}"));         // authenticate a reviewed managed-owner dispatcher
            emitter.instruction(&format!("b.eq {direct}"));                     // only this local branch selects the shared direct adapter
        } else {
            emitter.instruction(&format!("cmp {callback}, {scratch}"));         // authenticate a reviewed managed-owner dispatcher
            emitter.instruction(&format!("je {direct}"));                       // arbitrary callbacks keep their handler even in a closed program
        }
    }
    abi::emit_jump(emitter, &protected);
    emitter.label(&direct);
    abi::emit_jump(emitter, DIRECT);
    emitter.label(&protected);
}

/// Invokes an authenticated callback without installing a redundant jump buffer.
pub fn emit_direct_entry(emitter: &mut impl Emitter) {
    emitter.label_global(DIRECT);
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    abi::emit_cmp_reg_to_symbol(emitter, stack, crate::stacks::STACK_LIMIT_SYMBOL);
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("b.hs __rt_cleanup_release_direct_stack_ok");       // preserve the protected helper's stack-floor check
        abi::emit_jump(emitter, "__rt_stack_overflow");
        emitter.label("__rt_cleanup_release_direct_stack_ok");
    } else {
        emitter.instruction("jb __rt_stack_overflow");                          // direct retirement still rejects an exhausted native stack
    }
    abi::emit_frame_prologue(emitter, 16);
    let callback = if emitter.arch() == Arch::AArch64 { "x9" } else { "r11" };
    let result = abi::int_result_reg(emitter);
    abi::emit_reg_move(emitter, callback, abi::int_arg_reg_name(emitter, 0));
    abi::emit_reg_move(emitter, result, abi::int_arg_reg_name(emitter, 1));
    if emitter.arch() == Arch::X86_64 {
        emitter.instruction("mov rdi, rax");                                    // honor both the C and internal unary callback conventions
    }
    abi::emit_call_reg(emitter, callback);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}
