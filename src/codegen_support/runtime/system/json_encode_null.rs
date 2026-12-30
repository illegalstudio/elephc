//! Purpose:
//! Emits the `__rt_json_encode_null` runtime helper assembly for json encode null.
//! Keeps PHP builtin semantics, libc/syscall boundaries, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - JSON encoders are emitted formatter state machines; escaping, type tags, and buffer growth are observable PHP behavior.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::sentinels::emit_branch_if_null_container;
use crate::codegen_support::abi;

/// Emits the `__rt_json_encode_null` runtime helper.
///
/// dispatches to the target-specific emitter. On ARM64 the result registers are
/// `x1` (string ptr) and `x2` (string len). On x86_64 the result registers are
/// `rax` (string ptr) and `rdx` (string len).
pub(crate) fn emit_json_encode_null(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_json_encode_null_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: json_encode_null ---");
    emitter.label_global("__rt_json_encode_null");

    abi::emit_symbol_address(emitter, "x1", "_json_null");                      // load page of "null" string
    emitter.instruction("mov x2, #4");                                          // length of "null"
    emitter.instruction("ret");                                                 // return
}

/// Emits the entry check of a container encoder: a null container word encodes as `null`.
///
/// Arrays and hashes store a null element of a container type as the null word under the
/// container's tag, so every nested encoder can receive one. `prefix` keeps the labels unique.
pub(super) fn emit_null_container_entry(emitter: &mut Emitter, prefix: &str) {
    let (value, scratch, jump) = match emitter.target.arch {
        Arch::AArch64 => ("x0", "x9", "b"),
        Arch::X86_64 => ("rax", "r10", "jmp"),
    };
    let null_label = format!("{prefix}_null_container");
    let live_label = format!("{prefix}_live_container");
    emit_branch_if_null_container(emitter, value, scratch, &null_label);
    emitter.instruction(&format!("{jump} {live_label}"));                       // a live container takes the ordinary encoder path
    emitter.label(&null_label);
    emitter.instruction(&format!("{jump} __rt_json_encode_null"));              // tail-call the literal encoder, which returns the same slice registers
    emitter.label(&live_label);
}

/// Emits the `__rt_json_encode_null` runtime helper for the x86_64 Linux ABI.
/// Returns the address of the static `"null"` literal in `rax` and its byte length (4) in `rdx`.
fn emit_json_encode_null_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_encode_null ---");
    emitter.label_global("__rt_json_encode_null");

    abi::emit_symbol_address(emitter, "rax", "_json_null");                     // materialize the address of the static JSON null literal
    emitter.instruction("mov rdx, 4");                                          // return the byte length of the JSON null literal
    emitter.instruction("ret");                                                 // return the borrowed JSON literal slice in the x86_64 string result registers
}
